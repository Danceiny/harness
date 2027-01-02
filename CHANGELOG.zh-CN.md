# 更新记录

[English](CHANGELOG.md)

本项目所有值得注意的变更都记录在这里。格式遵循 [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)，项目遵循[语义化版本](https://semver.org/spec/v2.0.0.html)。

## [Unreleased]

## [0.2.32] - 2027-01-02
- **你在 Orca 里打的字算你说的，Orca 加在上面的注释不算。** <!-- cli fix typed-under-orca-notes -->
  以前消息开头只要有这种注释，整条都不收：你在下面打的字既进不了摘录，整理历史要求时也看不到。现在只去掉注释，连同它带的清单和引用。几个人共用一个 Agent 时，别人打的字不收；Orca 不会每条都说明是谁写的，没有说明的那些以前会算成你说的，现在也不收。分不清是谁写的，或你的话从哪里开始时，注释下面的也不收（[发出去什么](docs/sessions.zh-CN.md#提炼出值得记住的)）。有这种话的会话会再待审一次，以前没找到你说过什么的会话也一样。什么算批准，没有变。
  在 Claude 桌面应用里由一个会话开另一个会话、Orca 派活或自己开始干活，或 Orca 里的 Agent 互相写信时，这些文字就写在人打字的位置。`harness session distill` 把它们当成你的话发给模型，提议就可能引用它们来说明你想要什么；`harness govern` 也把它们算进你提的要求。现在两者都看这一轮由谁发起，以及这类文字固定的开头。这些会话仍在 `harness session list` 里，标题不变；只有程序说过话的会话不再送给模型读。工具没有标明是谁写的，仍算你的（[发出去什么](docs/sessions.zh-CN.md#提炼出值得记住的)）。以前留下的提议标注不变：保留之前先看引文是谁说的。在 `harness govern` 里，含有这类任务说明的会话会再待审一次：你决定过的不会再问，还没决定的等这次审完再列出来。
- **验证门禁占用整机重型槽位。** <!-- cli fix gate-host-slot -->
  `harness verify` 和 `harness queue run` 先在共享的工程师主目录里等待重型槽位，再占位置槽位。嵌套调用不再占第二次。
- macOS 上交换区剩余不足 1 GiB，或已用达到 95%，即使空闲内存比例看起来还健康，也判为 critical。交换占用高但仍有余量，本身仍不算压力。 <!-- cli fix mac-swap-critical -->
  host-104 夹具在状态目录或所监视的根目录消失后退出，被杀掉的测试不会留下 watcher（→ [主机资源](docs/host-resources.zh-CN.md)）。
- 默认按结果拆分混合消息，单次操作无需单独建任务。 <!-- cli feature intent-routing -->
- 预览路由时优先展示相关任务，并排除其他工作树的候选项。 <!-- cli feature route-preview -->
- 任务已写入但收件箱尚未确认时，可恢复同一请求，避免重复创建任务。 <!-- cli fix route-recovery -->
- 观察期到期不会自动关闭任务，其他未兑现的承诺仍会阻止关闭。 <!-- cli feature observation-window -->
- 调查任务需要结论和可复核的依据才能验收。 <!-- cli feature responsibility-acceptance -->
- 新证据推翻旧结论时可重开原任务，保留历次闭环记录。 <!-- cli feature task-cycles -->
- 支持离线比较人工标注与分诊结果，标出未测量的指标。 <!-- cli feature lifecycle-replay -->

## [0.2.31] - 2027-01-02
- 文件系统报告删除后文件仍存在，或读取被忽略的依赖元数据失败时，LayerFS 会要求重新核验。 <!-- cli fix layerfs-unreadable-dependency -->
- 同一次任务复核只查找一次嵌套仓库，基本功检查与测试检查共用本次结果。再次打开时会重新查找。 <!-- cli fix review-shared-roots -->
- 遇到读不到的目录或仓库查找达到上限，复核会明确报错，避免漏掉改动。 <!-- cli fix review-incomplete-roots -->
- Git 差异读取失败时显示缺失的证据。比较不完整时不再宣称没有改动。 <!-- cli fix review-missing-diff -->
- 工作树干净时，核对当前索引、子模块和未跟踪文件后直接使用提交树。工作树有修改或状态不明时仍构造完整快照。 <!-- cli feature review-index-delta -->
- 再次打开复核时，历史记录一致即可复用频繁改动文件的统计。浅克隆补全历史后重新计算。 <!-- cli feature review-history-index -->
- 慢复核自动在本机保留目录遍历、子进程、Git 和页面渲染的分段计数与耗时。 <!-- cli feature review-local-profile -->
- LayerFS 状态已包含完整改动时省去重复查询。预览截断时仍读取全部分页。 <!-- cli fix layerfs-inline-delta -->
- LayerFS 分页出现重复路径、游标不前进或总数不一致时不再复用验证凭据。 <!-- cli fix layerfs-changing-pages -->
- 没有涉及产品代码的改动跳过 90 天产品历史查询。产品代码改名后仍检查旧路径。 <!-- cli fix review-docs-history -->
- Agent 声明时带上的命令先由绊线读一遍。不需要审批的命令不开单；读出来是红线或另一场景的，不按声明的名义开单。人自己输入的声明照原样开单。 <!-- cli fix approval-declared-command -->
- `harness auth replay` 新增 `operation_chains`：按 PR、分支、输入或文字认出同一操作的重提，并说明重提时前一张申请的状态。 <!-- cli feature approval-operation-chains -->
- 一次同意只覆盖一次合并：同一项目里同一仓库的同一 PR、同一头提交、同一合并方式换了写法、换了检出或改由声明提出时，沿用已立案的那张申请；还没用掉的同意由命令运行时用掉，人明确拒绝过的沿用拒绝。换头提交或合并方式是新问题；红线、变更冻结和其他机器上的变更每次都问；在合并之外多做了事、或把它藏在包装器后面的一行不算这个合并。对声明说的 `always` 不论命令怎么写都覆盖。 <!-- cli feature approval-one-merge-one-yes -->
- 同一契约问题在一个仓库里只答一次：别的检出给出同一段文字的答复，会决定后来来到这段文字的检出，同意记一个月；不开单，也不再问人。 <!-- cli feature approval-contract-per-repository -->
- 针对有自己目标的普通问题——某个接收方、某个仓库、某条依赖或所问的那件事本身——求批通知末尾多一行 `Always:`：带 `--always` 的批准写法，以及这个目标此前被批准的次数。 <!-- cli feature approval-always-line -->
- `harness auth replay` 的 `operation_chains` 读出推送方式和触发工作流的仓库，不把不同仓库的合并相连，`chains` 只数有重提的操作，并报告 `same_second_ties`。 <!-- cli fix approval-chains-hardening -->
- shell 读取器读一行读得和 shell 一样远：算术展开、参数展开、定界符没加引号的 here-document，以及替换里套着的 `case` 分支、here-document、带注释的引号替换，里面运行的命令都读得出来；`#` 不再提前闭合 `$(…)`，`${…}` 不再在自己内部的替换里遇到一个花括号就结束，shell 读不成算术的 `$((` 按 shell 的读法当作子 shell，代码块输出的内容也能到达它后面的管道。深于读取深度的内容留成一段，门禁拒绝这一行，而不是运行它看不见的东西。`&>` 前面的数字按 shell 的读法是一个词。以下几种在真实 shell 里会再跑一次合并、读出来却什么都不是，现在也读得出来：定界符写成 `$'…'` 的 here-document、以 `\r\n` 结尾的 here-document、双引号里转义的反引号、替换里同一行的两个 here-document、和自己的选项写在一起的 `env` 拆分串（`env -iS '…'`），以及双引号里的展开里、here-document 里的引号。 <!-- cli fix shell-reader-expansions -->
- 程序名没有写成名字的一行直接拒绝，不去猜：`x` 为空时 `${x}npm publish` 就是 `npm publish`。这一行自己设置的变量会被写出来（`X=gh; $X pr merge 12` 就是它本来的那次合并）。bash 和 zsh 会在不同地方结束的一行——双引号里的展开里又写了引号——同样拒绝，因为它后面的内容不是同一件事。 <!-- cli fix shell-reader-named-program -->
- 一条合并只有在整行都是平实的字——没有被 shell 展开、引住或分组的东西——旁边最多一个用 `&&` 连接的 `cd`、后面什么都没有时才算一个操作：管道、`||`、`&` 都会让别的命令的退出码顶替合并的退出码。一次触发多条绊线的一行、项目自己的规则，各问各的；人自己敲的声明就是动作本身，用掉那次同意。 <!-- cli fix approval-merge-plain-line -->

## [Desktop 0.0.6] - 2027-01-02
- 从侧栏打开当前任务的统计设置。
- 全选入口支持首次连接已验证组织。
- 旧版部分授权可一次升级。
- 回车或拒绝时保留原范围。
- 个人项目可以交互选择接收方。
- 个人项目可选择已连接团队。
- 没有团队也能参与社区统计。
- 同一仓库的不同克隆独立设置。
- 团队授权变化时暂停关联项目上报。
- 可查询是否只对当前项目生效。
- 切换接收方时清除旧接收方的待发数据。

## [0.2.30] - 2027-01-02
- 全选入口支持首次连接已验证组织。
- 旧版部分授权可一次升级。
- 回车或拒绝时保留原范围。
- 个人项目可以交互选择接收方。
- 个人项目可选择已连接团队。
- 没有团队也能参与社区统计。
- 同一仓库的不同克隆独立设置。
- 团队授权变化时暂停关联项目上报。
- 可查询是否只对当前项目生效。
- 切换接收方时清除旧接收方的待发数据。
- **目录没了的任务又能检查和关闭了。** <!-- cli fix task-folder-gone -->
  任务还没结束，它的工作树可能已被删掉或归还。此前这样的任务再也检查不了：`harness dod check` 和 `harness done` 以 `cannot tell what project … is` 结束，或者报 `cannot read git status`。现在它们会说明目录没了，以及哪条命令有用。在同一仓库的另一个检出里运行 `harness task focus <id>`，任务就跟着换过来，命令用一行说明，任务日志里也会记下。改动仍从任务开始的地方算起。目录还在、在另一个仓库里，或者这个检出缺它的一部分提交时，任务留在原处，缺的提交会被点名。harness 归还工作树时，会点名在那里检查的未结束任务（[怎么做](docs/concepts.zh-CN.md#任务)）。

## [0.2.29] - 2027-01-02
- 为 LayerFS 冷启动挂载单独放宽超时，状态查询仍沿用短超时。 <!-- cli fix layerfs-mount-timeout -->
- 复核页、签字说明和任务范围共用一次检出快照，避免重复扫描工作区和运行声明的输入命令。 <!-- cli fix review-snapshot -->
- 升级后从本机封存记录核对完整命令。只凭相同缩写无法消除失败提示。 <!-- cli fix review-legacy-retry -->
- 接手时提示无法核验的早期失败，不展示失去完整性保障的内容。 <!-- cli fix resume-unverified-failure -->
- 核对递归子模块状态时优先使用 Git 内置查询，格式不受支持时沿用标准命令。 <!-- cli fix submodule-status-cost -->
- 校验键保留第一个子模块的完整提交号及含空格的路径，无法读取或存在冲突时停止复用旧结果。 <!-- cli fix submodule-input-identity -->
- 第一个新通道就优先用匹配且可读的 LayerFS 基线，保留指定和已有工作树。 <!-- cli fix layerfs-first-lane -->
- 自动通道回退 Git 时说明 LayerFS 基线缺失、不匹配或不可读的原因。 <!-- cli fix layerfs-fallback-reason -->
- 当子模块的目录名与另一个目录加版本说明的文本相同时，拒绝复用旧验证。 <!-- cli fix submodule-path-collision -->
- 通道列表及其 JSON 输出保留创建时的后端选择，区分 LayerFS、Git 和指定的工作树。 <!-- cli feature lane-list-backend -->

## [Desktop 0.0.5] - 2027-01-02
自 Desktop 0.0.4 以来内置 CLI 的变化。
- 已连接团队可一步选择当前允许的全部类别。
- 全选提示明确说明列表会替换选择。
- 授权后校验保存结果并展示实际覆盖数量。
- 状态中区分未生效类别与管理员上限。
- 区分相同退出码的拒绝和验收未通过。
- 本机预览可区分分类结果与历史调用。
- 仅在允许操作统计时上传验收结果分类。
- 手动驱动、调度和并行通道防止同一检出目录重复执行。
- 驱动退出后仍存活的执行组保留执行权。
- 没有执行占用时不创建执行锁文件。

## [0.2.28] - 2027-01-02
- 已连接的组织可一步开启当前允许的所有类别。
- 从全选提示移除易误选的子集示例，明确列表会替换选择。
- 保存后复核授权并回显真实生效数，避免只看到发送已开启。
- 状态查询单独列出未生效类别，避免与策略上限混淆。
- 区分验收未通过与同为退出码 2 的权限拒绝。
- 本地预览可查看验收和关单结果，历史调用保留未分类。
- 私有操作看板区分验收判定和其他错误，不传任务内容。
- 单独展示排除自动钩子的正常退出率。
- 策略拦截不再生成审批提示。
- 合并重复的契约提醒。
- 防止驱动、并行通道和调度器重复认领执行。
- **手动 drive、后台 lane 与调度派发共用同一份执行权。** <!-- cli fix unified-execution-claim -->
  `harness drive`、`harness lane start` 与 `harness schedule --once`/`--watch` 在写入开始前对每个任务和检出申请同一份执行权，两个入口不会同时写同一任务，两个并发申请只会留下一个持有者。交接只在存活判定确认旧持有者结束后发生：活着的 pid 永不被抢占，驱动消失后仍在运行的执行器进程组继续持有，读不到状态或未记录 pid 的持有者作为「状态未知」报告并拒绝，过期租约只被点名而不算退出证明。每个持有者记录代次，只有当前代次可以记录结果，旧代次的迟到结果会被拒（见[全局调度](docs/global-scheduler.zh-CN.md#统一执行权)）。

## [Desktop 0.0.4] - 2027-01-02
以下变化来自随应用分发的 CLI 和 Mac 构建。
- 内置 CLI 按接收端记住遥测类别。
- 升级保留旧版部分授权，不自动加入业务统计。
- 旧客户端写入共享状态后仍保留新版类别选择。
- 缩小授权后过滤队列中的未授权计数并保留有效回执。
- 受管工作区可限制可外发类别。
- 分支评审可查看任务关联的检查。
- 恢复工作时展示遗漏的检查失败。
- 交付报告可按同一业务成果汇总跨仓库投入。
- 策略阻止的操作不再进入审批队列。
- 审批超时不再被学习为主动拒绝。
- 恢复 Rust 1.96 的 Mac 构建兼容性。

## [0.2.27] - 2027-01-02
- 按接收端一次选择遥测类别，同类别后续指标沿用已有授权。 <!-- cli feature category-consent -->
- 升级时保留原有授权和待发回执，只在需要时集中询问一次。 <!-- cli feature category-migration -->
- 设备、工作区和私有组织策略可按类别限制外发。 <!-- cli feature category-ceilings -->
- 按去重后的组织上报批次查看类别覆盖与协议分布。 <!-- cli feature category-coverage -->
- **恢复工作时提示其他检查的失败，分支复核直接带出任务证据。** <!-- cli feature delivery-defaults -->
  关单和周期报告自动汇总检查与重试。已授权的接收端可在私有看板中查看聚合计数。
- **从任务整理复核材料，保留重试前的失败，跟踪交付反馈。** <!-- cli feature delivery-review -->
  分开记录人工、等待、实际使用的能力版本和回滚。已有任务复核页也会提示重试通过前的失败。
- **按跨仓业务交付计算每笔合格交付的投入。** <!-- cli feature delivery-cost -->
  `harness record --deliveries FILE --json` 读取指定的本地样本，计入失败尝试，分列未知成本，核对回访证据后再比较相同输入的几组结果。
- WebKit 绘制前先显示原生骨架屏，网页接手后保留加载提示直到任务返回。 <!-- desktop fix desktop-startup-first-paint -->
- 在 Mac 菜单栏查看或复制启动各阶段耗时，工作台无法打开时也可用。 <!-- desktop feature desktop-startup-diagnostics -->
- WebKit 内容进程异常退出后自动重新加载，连续崩溃时停止重试并提示手动恢复。 <!-- desktop fix desktop-renderer-recovery -->
- 工作台脚本加载失败时，窗口内会立即提供重新加载入口。 <!-- desktop fix desktop-module-retry -->
- 启动时展示当前账户的只读任务统计与上次同步时间，超过一天或账户不明时不显示。 <!-- desktop feature desktop-count-snapshot -->
- 手机和桌面共享进行中的读取，等待命令返回期间不再锁住整个工作台。 <!-- desktop fix desktop-phone-reader -->
- 读取过程中发生写入时丢弃过期结果，避免旧状态覆盖新操作。 <!-- desktop fix desktop-stale-write -->
- 后台轮询只有时间变化时不再重绘任务。 <!-- desktop fix desktop-unchanged-poll -->
- 治理模块按需加载，加载失败可在任务治理页重试，其他页面仍可使用。 <!-- desktop fix desktop-lazy-governance -->
- 从 Mac 菜单栏重新加载卡住的窗口，无需退出应用或中断手机访问。 <!-- desktop fix desktop-manual-reload -->
- **任务启动的东西，从任何目录登记的都找得到，也能归还。** <!-- cli fix leases-by-task -->
  从别的项目、或不在任何项目里为任务登记的租约，以前任务的 `leases` 项和 `harness gc --task` 都看不到：服务还在运行，这一项却判
  `PASS`，任务可以完成。现在两者都按任务查找。只归还登记给这个任务的；属于别的任务的、没有登记给任何任务的、hook 在别的项目里发现的，
  一律不动。不带 `--task` 的 `harness gc` 和以前一样。没有项目的地方也能用 `harness gc --task`，在那里用
  `harness lease add` 登记的东西算到手头任务名下。租约的 `--cleanup` 命令现在在登记时所在的工作区执行（当时没有项目的，
  就在当时的目录），不再在你归还它时所在的项目里执行。那个地方已经不在时，`harness gc` 在一个空目录里执行它，并写明这一点，
  因为换一个检出，同样的名字指的是别的东西；`harness lease release <id>` 则在你所在的目录执行。换过检出的任务不再需要 `gc --all`。
- **成功构建后默认回收冷缓存。** <!-- cli feature default-cold-caches -->
  `harness resource run` 根据直接运行的工具选择 Go、TypeScript、Rust、Gradle、PHPUnit 或 Python，
  仅在空闲时回收七天未修改且可重建的缓存。设置 HARNESS_RESOURCE_AUTOCLEAN=off 可关闭。
  [查看范围及手动预览方法](docs/host-resources.zh-CN.md)。
- 磁盘空间紧张时，自动跨工作区回收冷缓存，正在构建时让路。 <!-- cli feature cache-pressure-recovery -->
- **一次盘点多个工作树的编译缓存。** <!-- cli feature workspace-cache-reclamation -->
  `harness resource prune --under ~/work` 发现嵌套缓存并按目录预览可回收字节。加 --apply 后分批执行。
  [范围和限制](docs/host-resources.zh-CN.md)。
- **凡是用到 `--task` 的命令，都可以只写任务编号的一部分，和帮助里说的一致；任务不存在时拒绝执行。** <!-- cli fix task-option-names-a-task -->
  `prove`、`auth request`、`worker use`、`worker deliver`、`evidence list` 和 `archive` 以前把传入的文字原样使用：为 `load-test`
  证明的运行记在 `load-test` 名下，任务自己的证据里看不到它。对不上任务的名字也照常通过，没有任何提示；`verify` 和 `report` 同样放行，
  只是不再理会这个任务。现在先换成完整编号；对不上任务，或对上不止一个时报错，什么也不执行、不记录。已经移交给别人的任务，
  它的完整编号同样被拒绝，哪怕另一个任务的编号正好以它开头。`team wake` 和 `decision propose` 以前拒绝部分编号，现在接受；
  `harness clock --task` 在项目之外也能用。不给 `--task` 时一切照旧。
  已经不在这里的任务，仍可按完整编号列出它的证据，列表会写明这一点。以前按部分编号记下的内容保留原名，用 `harness evidence list` 可以看到。
- **清理测试留下的文件时，不会再删到还在跑的那一次，也不用任何人等。** <!-- test gate-leaves-nothing-behind -->
  `scripts/rust-test.sh` 会删除被强制杀掉的运行留下的目录，并用 `ps` 判断那次运行是否已经结束。但在 Mac 的沙箱里 `ps` 启动不了，换了时区或语言，
  `ps` 给出的启动时间又不一样：这时还在跑的那一次会被当成已经结束，目录连同测试文件一起被删。现在 `ps` 必须同时查得到发问的这次运行；
  同一进程号上跑的还是这个脚本，就算那次运行还在。说不准的时候，或者测试启动的东西还在命令行里写着这个目录，就等两天没有新内容再删。
  删除改在后台进行，先删大文件。以前下一次运行要等它删完，占着槽位，也算进自己的时限；被中断的运行只有几秒可以删，而安全软件逐个检查文件的
  Mac 忙起来时，一秒有时只删得了八个。别的用户的运行留下的不删，没写明是谁的也不删。
- **多个工作区同时提出相同契约变更时只发一条求批通知。** <!-- cli fix contract-delivery-race -->
  渠道响应慢时，后来的工作区先等投递回执，首条投递失败后仍能补发。审批回放将求批和撤回通知分开统计，
  也会显示共用其他工作区通知的申请数。
- **申请前提示 Agent 核实输入块和固定头提交的合并。** <!-- cli fix approval-context-check -->
  同项目出现反例后暂停同类提示。本地回放单列这些线索、重复核对次数和快速撤回的漏报原因。
  同秒申请一起学习，编号不影响预测。
- **固定头提交的合并命令只申请一次。** <!-- cli fix approval-pinned-order -->
  PR 编号后可按任意顺序指定合并方式、仓库和完整头提交，执行时仍须与申请原文一致。
  人工决策计数排除未经确认的终端拦截。撤回预测区分退回批准和未见答复的申请。
- **合并申请缺少头提交时先核对 PR。** <!-- cli fix approval-declaration-retries -->
  普通审查任务可先核对，遇同类反例暂停提示。指定仓库和完整提交的合并即使开启计数，
  也可预先建立一张仅用一次的申请。明确拒绝在有效期内约束原样重试。
  终端提示单独计时，不妨碍恢复后的首次表单展示。
- **回放单列审批候选解决的弃权和损失的正确预测。** <!-- cli fix approval-replay-provenance -->
  缺少项目的申请互不提供先例。重试改变审查条件时，保留原判断依据，供离线对照使用。
- **回放分开统计策略拦截、等待超时与授权过期。** <!-- cli fix approval-wait-recovery -->
  任务等待超时后，申请仍可答复。首次等待到期后，五秒内的并发重试只给出一次表单提示。
- **审批学习区分终端默认拒绝和明确拒绝。** <!-- cli fix approval-keyboard-default -->
  空回车、输入结束和目标拼错仍阻止执行，不再作为人工拒绝训练。来源不明的旧终端拒绝不能单独验证拒绝识别。
- **重复申请已消费的合并操作前先核对 PR 结果。** <!-- cli fix approval-spent-merge-check -->
  同一任务在原工作区重复相同命令，或从取证命令中取出合并操作重试时，先提示核对结果。
  再次执行仍需授权。审批回放区分答复后撤回，
  迟到的预测不计入实测成绩。另有离线对照检验固定头提交的合并申请能否在冷启动时预测。
- **别的会话派的活，不再算成你说的话。** <!-- cli fix given-is-not-said -->
  在 Claude 桌面应用里由一个会话开另一个会话，或由 Orca 派活时，任务说明就写在人打字的位置。`harness session distill` 把它当成你的话发给模型，提议就可能引用它来说明你想要什么；`harness govern` 也把它算进你提的要求。现在两者都看这一轮由谁发起，以及这类说明固定的开头。这些会话仍在 `harness session list` 里，标题不变；只有程序说过话的会话不再送给模型读。工具没有标明是谁写的，仍算你的（[发出去什么](docs/sessions.zh-CN.md#提炼出值得记住的)）。以前留下的提议标注不变：保留之前先看引文是谁说的。在 `harness govern` 里，含有这类任务说明的会话会再待审一次：你决定过的不会再问，还没决定的等这次审完再列出来。
- **Qoder 干活时你打的字，算你说的。** <!-- cli fix typed-while-qoder-works -->
  以前它们没有进摘录，整理历史要求时也看不到。有这种话的会话会再待审一次。
- **从材料和目标开始工作，按岗位复用审核过的经验。** <!-- cli feature scoped-org-methods -->
  [材料核验和动态工作流](docs/workflow.zh-CN.md)支持在没有 Git 的目录核对出处，现场验证按项目当前能力执行。
  私人建议由员工提交、负责人按岗位审核。公开和定向版本需另行确认，接收方自行决定是否采纳。撤回通知经同步核验后生效。
- **子 Agent 的报告不再算作人说的话。** <!-- cli fix agent-reports-are-not-messages -->
  子 Agent 的报告和其他会话发来的消息，原先会记成人的消息（`M-1`），用 `--from` 要人的话的命令也就把它们当成了人的话。现在不再记录它们，同一条提示词里人写的话照常记下，话里提到 Agent 工具的标签时也不丢字。以前记下的报告留在记录里，在 `harness inbox list --all` 中标出；凡是以人的话为准的命令都会拒绝引用，并说明原因。收到报告不再算新的一轮：停止被拒绝的次数会一直累计，直到人再次发话（`max_blocks_per_turn`）（[详情](docs/concepts.zh-CN.md#收件箱前台)）。

## [0.2.26] - 2027-01-01
- 单列桌面工作台动作结果，区分界面与命令执行。 <!-- cli feature desktop-observations -->
- 统计 Orca 面板与工作台操作，不携带工作内容。 <!-- cli feature orca-observations -->
- 区分插件面板打开、刷新和草稿操作。 <!-- cli feature plugin-panel-observations -->
- 按固定动作区分集成工具调用结果。 <!-- cli feature plugin-mcp-observations -->
- 按同一批评分统计无需催促、无需决策的合格交付。 <!-- cli feature autonomous-closure -->
- 按枚举填报想法、交付、试用、成交和反馈落实，不接收客户数据。 <!-- cli feature reported-milestones -->
- 人工用时可按四档填报，独立于决策次数。 <!-- cli feature measured-attention -->
- 区分七日返工、明确稳定和缺少回访。 <!-- cli feature seven-day-observations -->
- 以主动反馈为分母统计帮助度。 <!-- cli feature feedback-observations -->
- 授权等待期间释放写锁，并保留并发撤回。 <!-- cli fix consent-writer-lock -->
- 将单次缓存查询、请求结果和命令计数合为一次写入。 <!-- cli fix lookup-write-coalescing -->
- 优先从组织私有 GitHub 配置仓库读取设置，兼容旧版。 <!-- cli feature private-org-settings -->

## [0.2.25] - 2027-01-01
- 按选中项目提交整理批次，重复请求只执行一次，也可显式选择所有已授权项目。
- 优先执行用户任务，剩余容量用于空闲整理，也可改用定时或手动模式。
- 将模型授权绑定到指定助手，允许项目覆盖，本地扫描不授予模型访问权。
- 派发前预留每日用量，验证另设上限。
- 异常恢复时保留进度，结果未知的调用不自动重发。
- 单独记录实际引用，区分召回与展示。
- 对有引用和可比价格的样本扣除治理成本，估算净收益。
- 按项目、成果类型和脱敏原文长度独立抽样。
- 对照原文和摘要中的要求，不执行原任务。
- 明确遗漏时停用问题成果，疑似问题追加验证。
- 重新整理已停用的成果，修订版通过验证后才允许复用。
- 提交后显示批次进度和完成数，单列跳过及待核对条目。
- 逐条对照压缩结果和对应版本原文。
- 暂停、恢复、取消或强停指定批次，不影响其他项目。
- 查看模型消耗、复用和预计节省的长期趋势。
- 发起专项验证并查看质量判定。
- 在工作台配置调度策略继承和项目预算覆盖。

## [0.2.24] - 2027-01-01
- 区分各项命令操作、自更新动作和钩子事件，不记录参数。 <!-- cli feature operation-counters -->
- 单独统计每条追问请求和 MCP 工具调用的结果，避免用进程退出码代替请求结果。 <!-- cli fix stream-request-outcomes -->
- 区分缓存不存在与读取出错，增加 1 毫秒和 5 毫秒耗时桶。 <!-- cli fix lookup-read-errors -->
- 在任务关闭时统计四项经济学检查联合通过情况，单列评分缺失。 <!-- cli feature closure-outcomes -->
- 按区间汇总主动查询的任务 Token 用量，缺失用量单列。 <!-- cli feature usage-bands -->
- 补投保留原始 UTC 日期，分批时保持同组分子分母完整。自托管请先升级接收端。 <!-- cli fix observed-day -->
- 追问流正常退出时统计队列丢弃和写锁超时。 <!-- cli feature stream-loss -->
- 保留升级前的自愿上报范围。用户可重新授权分享扩展汇总。 <!-- cli feature scoped-outcomes -->
- 识别大型 Git 配置中的组织来源，仍拒绝不明确的来源。 <!-- cli fix large-organization-config -->
- 已授权的组织可用 `harness telemetry send-now` 立即发送符合条件的汇总。 <!-- cli feature organization-send-now -->
- 手动运行 `harness self update` 时，安装器复制的源码构建可升级到经校验的新版正式包。后台检查不会替换源码构建，回滚会恢复来源标记。 <!-- cli fix source-explicit-update -->
- 使用 `harness gc --tasks` 审核目录失联的任务，确认分组并按原 ID 查询验收依据。 <!-- cli feature task-gc-archive -->

## [0.2.23] - 2026-12-31
- 离线查看本机保存的各组织设置。 <!-- cli feature organization-list -->
- 删除项目目录后仍可一次停止所有自愿团队上报。 <!-- cli feature organization-disconnect -->
- 加入前可验证私有团队配置，不发送统计。 <!-- cli feature organization-check -->
- 成员可在终端自愿加入组织统计，无需设备管理。 <!-- cli feature organization-consent -->
- 不同 GitHub 组织分别保存授权、队列和计数。 <!-- cli feature organization-isolation -->
- 每批团队数据发送前复核成员资格和已确认的接收地址。 <!-- cli feature organization-revalidation -->
- **被杀掉的 Rust 测试不会再把临时目录一直留到下次没人管。** <!-- cli fix rust-test-orphan-dirs -->
  `scripts/rust-test.sh` 在临时目录里记下这次运行的 pid、启动时间和检出路径。下一次运行只删除所有者已经不在、并且没有进程再点名的目录。没有这份记录的目录不动。`kill -9` 仍然跳过退出陷阱；留下的目录由下一次运行收回，不再一直留到有人手动删除。
- **门禁随它的那次运行一起停下。** <!-- cli fix gate-stops-with-its-run -->
  `harness verify` 或 `harness prove` 超时后，经 `harness queue run` 启动的命令（本仓库的 `make verify` 就是）原先会在后台一直跑完：别的检出要么白等它的槽位，要么和它同时跑门禁。现在命令和它启动的一切都会停下，槽位随即放出。Ctrl-C、`kill` 和关闭终端也一样，对 `harness queue run` 本身同样有效。`kill -9` 做不到：命令会继续跑，并像以前一样占着槽位（[原因](docs/architecture.zh-CN.md#重门禁占用位置槽位)）。
- 并行启动四条及以上通道时优先使用已绑定的 LayerFS 基线，Claude Code、Codex 与 Orca 沿用独立 Git 分支。 <!-- test layerfs-lanes -->
- Mac 预编译包仅支持 Apple Silicon。Intel Mac 用户可以通过 `--source` 从源码安装 CLI。Linux 继续提供两种架构的预编译包。 <!-- cli fix apple-silicon-only -->
- **桌面 app 仅提供 Apple 芯片版本。** <!-- docs fix desktop-intel-dmg-removed -->
  文档不再提供 Intel 磁盘映像：`docs/desktop.zh-CN.md` 只链接 `Harness-arm64.dmg`。打包脚本与磁盘映像工作流本来就只接受 `aarch64-apple-darwin`。Intel Mac 用户用 `install.sh --source` 从源码构建。
- **Rust 树已按 rustfmt 默认格式整理，`scripts/fmt-debt.txt` 为空。** <!-- cli fix fmt-debt-paid -->
  清单上的每个文件都单独格式化过。`make verify` 的 `fmt` part 对任何未格式化文件变红；这份清单只许变短，上面已经没有文件。分发表扫描现在也能读 rustfmt 折到下一行的分支。
- **`harness gc` 现在能归还 git 原先拒绝删除的已登记工作树（Fixes [#763](https://github.com/Danceiny/harness/issues/763)）。** <!-- cli fix gc-worktree-exceptions -->
  干净且含子模块的树，在确认子模块自己没有工作之后才会删除；git 不加 `--force` 会拒绝这种树，`--force` 只在这时用一次，不会用来解开写了原因的锁。没有原因的残留锁，以及树已成形后仍留着的 `initializing` 锁，会先解开。删除问的是这棵工作树自己所属的仓库，所以记下的根目录已经不在、或记成了父仓时，不会再因为 `No such file or directory` 或 `is not a working tree` 而留下。
- **MCP 实例扫描等待 `lsof` 的时间和等待 `ps` 一样长。** <!-- cli fix mcp-lsof-patience -->
  繁忙的 Mac 上 `lsof` 常常超过五秒。扫描于是把每条 stdio 对端都当成未检查，客户端已经离开的服务会停在 `unknown`，而不是 `orphan`。
- **Orca 插件的 `--try` 演示现在安装的是插件自身发布的版本。** <!-- cli fix orca-demo-pin -->
  `orca/handoff.sh` 仍钉在 v0.2.3 及其安装程序校验值上，而 `orca/src/version.ts`、`orca/src/commands.ts` 里的安装程序校验值，以及面板安装的发行版都已到 v0.2.22；`orca/README.zh-CN.md` 和面板的确认文案也还写着 v0.2.3。现在演示下载 v0.2.22 并核对 `commands.ts` 信任的校验值，工作进程副本用 `node orca/embed-demo.mjs` 重新生成，`node orca/demo-smoke.mjs` 会拒绝钉在其他版本或其他校验值上的演示（两者都从各自的来源读取）。它的证据断言也接受 v0.2.22 输出的 `(E-…) FAIL(1)` 行。
- **`harness schedule --rank rec05` 按 REC-05 排列就绪任务：满四小时提升、损害来自观察到的损害、每对相邻给出理由（Refs [#707](https://github.com/Danceiny/harness/issues/707)）。** <!-- cli feature rec05-rank-ordering -->
  `rust/src/schedule_rank.rs` 是 `experiments/rec-05/schedule.py` 的忠实 Rust 移植：同样的 17 个夹具与 2 个闭环场景对照各自手写期望重放通过（`cargo test --test schedule_rank`，测试输出即对照表）。带 `--rank rec05` 时 `harness schedule` 使用它：就绪满 `promote_after`（14,400 秒）的任务进入提升道、排在所有更晚就绪者之前，其余就绪任务按实际损害（本单元服务或沿 `needs`/合并边被挡任务上观察到的损害，每个来源只计一次，环在两侧点名）、再按就绪先后、再按键名；每行带 `rank`、`lane`、`promoted`、`rec05_damage`、`ahead`/`behind` 与两两理由。循环依赖两方都等待并写明 `死锁：T-a → T-b → T-a`，环外任务照常就绪；声明 urgent/P0 却无观察损害的任务损害为 0，排在有损害与已提升任务之后；持续更高损害到达也不能越过等待任务满四小时的提升。不带该参数时预览不变（`--rank priority`）。`cargo test --test rec05_rank` 用真实二进制在临时 home 里验证同一组规则。

## [0.2.22] - 2026-12-31
- 企业接收端可要求独立的只写凭据。 <!-- cli feature managed-ingestion-key -->
- 管理员可禁用全部细分维度，即使接收端要求也不会发送。 <!-- cli feature managed-base-only -->
- 小规模试运行可设置首次收到回执前的初始抽样率。 <!-- cli feature managed-initial-sampling -->
- 遥测状态展示当前受管策略的到期时间。 <!-- cli feature policy-expiry-status -->
- 可检查最近一次确认送达时间，区分已配置与实际送达。 <!-- cli feature collector-ack-status -->
- 收到非法采样回执时保留待发汇总。 <!-- cli fix reject-invalid-receipts -->
- 退避期间手动刷新会保存跨日轮转及原抽样结果。 <!-- cli fix persist-retry-rotation -->
- **含子模块或带无原因 git 锁的已租工作树，`harness gc` 现在也会归还。** <!-- cli fix gc-submodule-locked-worktrees -->
  `git worktree remove` 会拒绝任何含已初始化子模块的工作树（干净的也一样），带锁的工作树同样会被拒绝，`gc` 把它们报成 KEPT，几乎腾不出空间。现在 harness 先按自己不变的标准证明不会丢东西——父仓库和每个已初始化子模块各自读取（无未提交改动、HEAD 被分支持有、没有 HEAD 和远程都不持有的本地分支或标签）——再以 `--force` 重试删除，强制建立在 harness 自己的证明上，而不是 git 的默认。子模块有未提交改动时工作树保留，并写明是哪个子模块、几处改动（`it has uncommitted changes in submodule mod (1 path)`），绝不强行删除。带原因的 git 锁会保留工作树，归还结果写明原因和 `git worktree unlock <path>` 解锁方式；没有记录原因的裸锁则在干净且已租的工作树上先释放再删除，并在归还结果里说明。没有租约的工作树仍然只点名，现在会显示锁及原因（Refs [#763](https://github.com/Danceiny/harness/issues/763)）。
- 手工登记任务根工作树且未指定清理命令时，若工作树干净且远端跟踪分支或标签包含 HEAD，归还租约会保留目录供任务最后检查，含子模块也适用（#778）。
- **`harness verify` 会说明跑了哪些分项及原因，并写明纯文档变更的验证路径（Refs [#668](https://github.com/Danceiny/harness/issues/668)）。** <!-- cli fix docs-only-verify -->
  声明了 `[[gates.part]]` 的项目，每次 `harness verify` 输出都会带上选择理由：运行了哪些部分及各自读取的变化文件、哪些部分沿用了之前的通过记录；或者说明为什么改跑整条门禁（当前检出尚无通过记录、新工作树、某个部分都不读取的路径、混合部分、按仍然生效的条款处理待确认契约变更，或显式 `--whole`）。存在待确认的契约变更时绝不按部分跳过检查，整条门禁会一直运行到人接受为止。`harness verify --part ID` 标为开发检查，永远不能抵扣 `harness done`。新建任务和会话简报会带纯文档提示（直接运行 `harness verify`，不要预编译所有目标，`make docs-check` 是开发检查）；AGENTS.md、CONTRIBUTING.md、docs/concepts.md 和 docs/cli.md 的中英文版都写明了这条路径。
- **`harness schedule` 为同一工程师的多个项目列出按任务编号去重的统一清单：每个等待任务写明原因，损坏记录单独报错（Refs [#706](https://github.com/Danceiny/harness/issues/706)）。** <!-- cli feature unified-task-list -->
  预览对当前工程师跨项目的全部任务按编号去重：`ready` 列出可以开始的任务，`waiting` 列出其余任务并写明 `reasons`（人工保留、`paused`、受阻及所需事项和请示、未满足的依赖、项目根目录缺失或为空）。暂停的任务绝不会进入 `ready`。读取失败、状态未知或记录编号与目录不符的记录逐条报在 `gaps` 里，不作为任务列出；`harness govern scan` 与 `harness govern overview` 报出相同的缺口。只读取当前工程师自己的目录，同一台机器上其他工程师的任务不会出现。`cargo test --test unified_task_list` 用真实二进制在临时 home 里验证。
- 离线工作区回放计入准备成本、复核目标依赖，并在断连后保留未知状态 ([#539](https://github.com/Danceiny/harness/issues/539)). <!-- test workspace-route-cost -->

## [0.2.21] - 2026-12-31
- **命令族和金字塔追问新增可选汇总统计。** <!-- cli feature aggregate-telemetry -->
  个人安装默认关闭。可查看[本地统计](docs/telemetry.zh-CN.md)或接入企业内部服务。官方采集保持关闭。
- **截止时间测试只在串行锁拿着真实 `PATH` 时才拉起子进程。** <!-- cli fix deadline-test-path -->
  另一个单元测试可能把 `PATH` 换成没有 `sh` 的目录，门禁就会因为子进程没能启动而失败。
- **队友加入共用的 git 仓库后会通知其他人。** <!-- cli fix exchange-join-notice -->
  打开推送跟随后，成员第一次出现就会同步，不必先手动同步也能把内容发给 `@名字`。
- **`harness exchange join` 接受这台机器已有的工程师 id。** <!-- cli fix exchange-join-long-id -->
  默认 id 长过交换用的名字时会缩短并保持可区分，加入时改为征求本人同意，而不再拒绝这个名字。
- **计划现在带有格式版本；旧计划和旧任务无需迁移即可读取，未知格式会点名拒绝而不是误读（Refs [#611](https://github.com/Danceiny/harness/issues/611)）。** <!-- cli feature plan-format-migration -->
  `PLAN.md` 的进度尾注和任务的 `plan` 索引都记录格式 v1。0.2.18–0.2.20 写的计划（尾注无版本、索引无 `format`）按 v0 读取并在下一次保存时升级，同时保留 `.PLAN.previous`。v2 或不认识的标记会被点名拒绝且不覆盖文件；写断的尾注仍是可用 `--recover` 修复的 `conflict`。正式计划出现前的旧任务照常加载，只有显式保存才登记。旧复核回执不复用（判 `invalid`），没有当前格式标记的旧 `revise` 也不算当前结论。任务包按 v0 导入并改写为 v1。
- **纠正和接手现在在 Codex 与 Claude Code 之间双向回放（Refs [#611](https://github.com/Danceiny/harness/issues/611)）。** <!-- cli feature plan-cross-host-replay -->
  两个宿主各自用新会话面对同一工程师主目录和检出：一个宿主保存或复核的计划、按任务归类的人类 `change`/`decision` 纠正、checkpoint、写断的 `.PLAN`、缺失的复核证据记录或缺失的起草证据，另一宿主的钩子都能看到并在修复、重新复核前拒绝。归类后的纠正缺少脱敏 `--note` 时，复核一律拒绝。
- **规划实验缺少真实留出集观察时报证据不足且不 rollout（Refs [#611](https://github.com/Danceiny/harness/issues/611)）。** <!-- cli feature plan-heldout-no-rollout -->
  `experiments/plan-quality/evaluate.py` 只把声明 `provenance: "live"` 的索引算作证据；fixture、synthetic、未声明来源的索引、缺行或缺少有效的 Grok Build 参照都会让宿主报 `insufficient` 并列出原因，校准恒报 `calibration`，`expand` 需要两个宿主都通过真实运行。README 增加留出集检查清单和明确结论：无留出集运行，不依据 fixture 做 rollout。
- **团队负责人可以指定成员共用的 git 仓库。** <!-- cli feature team-exchange -->
  `harness team exchange <repository>` 把地址写进签名名单。成员在加入团队、收到名单，或不带邀请码的 `harness team join`
  修复配置时，以自己的团队名加入，并打开推送后的自动同步。已经加入另一个仓库的成员留在原处。git 权限失败时团队网络保持可用，
  并说明 git 拒绝了什么。`harness team leave` 会在本机因团队而加入该仓库时一并离开
  （→ [团队网络](docs/team-network.zh-CN.md)）。
- **REC-05 回放基线按路径和内容守护，只有显式的单样例更新才写入（Refs [#722](https://github.com/Danceiny/harness/issues/722)）。** <!-- test replay-baseline-guard -->
  `experiments/rec-05/results/baseline.json` 列出 `policy.json` 以及 `fixtures/`、`scenarios/`、`results/` 下的每个文件及其 SHA-256。常规回放在运行前后比对路径与内容，任何被改写、添加、删除或改名的文件——包括回放运行期间发生的写入——都会失败并点名该路径；会重写整份录制结果的 `--write` 已移除。`python3 -B replay.py --update SAMPLE` 恰好命名一个夹具或场景，只重写该样例在 `results/replay.json` 里的条目和它改动到的摘要；未知样例、所选之外有文件改动、所选样例的期望不成立、其他样例的录制已过期，或两个 `--update` 参数，都会被拒绝且什么也不写。新增 19 个测试（共 82 个）守住干净通过、故意改写、添加、删除与改名、旧参数，以及更新只动命名样例；golden 语料已在 `rust/tests/support/baseline.rs` 执行同样的规则（`HARNESS_GOLDEN_ACCEPT=<case id>`）。
- 回放项目与主机预算、服务租约和临时存储实际释放量 ([#538](https://github.com/Danceiny/harness/issues/538)). <!-- test workspace-budget-replay -->
- **可向获授权的同事请示，解决后自动续办原任务（[#762](https://github.com/Danceiny/harness/issues/762)）。** 按成员和项目开启自动接手。CLI 监听服务核对已解决答复，在隔离工作树验证后继续原任务。 <!-- cli feature team-assist-resume -->
- **暂停的任务不再把它的会话退回去做已被叫停的待办清单（修复 [#494](https://github.com/Danceiny/harness/issues/494)）。** <!-- cli fix paused-task-todo-exemption -->
  `harness task pause`（或归类为 `--kind stop` 的收件箱消息）会清掉焦点和任务的会话认领，停止闸门于是看不到任务，对以 `TODO` 清单结尾的回复照样拒停。被人搁置的暂停现在把「从哪个会话手里拿走」记进 `paused_session`（运行暂停命令的会话；人从没有会话的终端暂停时，则是原本认领该任务的会话），无认领任务被人从终端暂停时由本轮开始于该任务的会话认领。待办与交接挑战把该暂停任务当作暂停处理，放行这个会话；别的会话停止仍被挑战，暂停任务不会被当作手头任务或队列候选，没有搁置的暂停（焦点移走）也不豁免任何检查。
- **首次运行 `harness init --id` 减少了不必要的 Git 启动。** <!-- cli fix init-git-starts -->
  在没有历史会话、包清单和项目关联线索的普通仓库中，初始化无需启动 Git 进程。无法确认工作区身份时仍会拒绝写入。启用 Endpoint Security 扩展的 Mac 默认最多并行运行 8 组测试，减少进程启动排队。显式并发设置仍然优先。
- 前端实验可在干净的 Git 工作树之间复用已核验的离线构建，并从每次命中追溯原始执行 ([#537](https://github.com/Danceiny/harness/issues/537)). <!-- test frontend-worktree-reuse -->
- **`dod check --no-run` 不再为未初始化的子模块重扫父仓库（Refs [#746](https://github.com/Danceiny/harness/issues/746)）。** <!-- cli fix dod-check-submodule-slow -->
  状态字符为 `-` 的未初始化子模块（其目录里没有自己的仓库）不再在该目录里被问 `git status` 和内容 id——在那里跑 git 会解析到父仓库并扫描整棵树，每个未初始化子模块各扫一遍；改为只把路径、固定的提交和一个 `uninitialised` 记号折进缓存键，已初始化的脏子模块仍会改变键并强制未命中。旧 `task.json` 里指向已不再是独立仓库的 baseline 路径按未改动报告，不再经由父仓库测量；harness 启动的每次 git 都带 `-c submodule.recurse=false`，所以用户的 `submodule.recurse=true` 既不改变结果也不放大开销。子模块清单每次判定只读一次。在一个 19 个子模块全部未初始化的受控副本上，对一个每个子模块各有一条旧 baseline 的任务运行一次 `dod check --no-run`，从 272 次 harness 启动的 git（16 个未初始化子模块目录各 16 次）降到 18 次，全部在根仓库。
- **按任务范围检查关单。** 任务开始前已有的暂存、未暂存和未跟踪文件保持原样时，不会触发无关验证、提交、推送或评审。覆盖原有内容会阻止关单。项目可约定本地补丁、本地提交、指定远程分支或 PR，并查看判定原因和实际执行耗时。 [#775](https://github.com/Danceiny/harness/pull/775) <!-- cli fix task-scoped-delivery -->
- **Harness 的 Orca 插件不再在后台自动更新（Refs [#766](https://github.com/Danceiny/harness/issues/766)）。** <!-- cli fix orca-plugin-auto-update -->
  插件激活和 `workspace.changed` 事件不再检查更新或执行 `orca plugin update`，去掉了 `automatic` 默认值和清单里的 `workspace.changed` 事件声明。**Harness Tools** 里的 **Check for updates** 和 **Update plugin** 只在点击时运行；自动更新插件交给 Orca 的 **Settings → Plugins** 管理器，遵循其关闭选项和 12 小时观察期。
- Mac 桌面版默认从 GitHub Release 下载 DMG 并校验 SHA-256。内置公钥的构建仍只接受签名更新。 <!-- desktop fix desktop-release-dmg -->
- **Mac 桌面应用支持退出时安装签名更新，也可以从菜单栏立即更新并重启。**
- PR 对比按场景展示行为变化。实测可将单位直接写进数值（如 120s 和 45s）。两张表都有时，行为表在前。
- **ChatGPT 插件与 MCP 服务器现在显示与 CLI 一致的版本号。** 中英文安装指南都指向最新发布版。
- **RSI 构建复用测试在同一隔离环境中执行预编译和复验（#439）。** 宿主的编译参数和个人配置不会再让测试误判为重复构建。
- **`harness rsi reverify` 复用仓库已有的构建，不再对 base 树冷编译一次（Refs [#439](https://github.com/Danceiny/harness/issues/439)）。**
  两个 RSI-012 pilot 把仓库的 `target/` 复制进临时目录，再用 `harness rsi reverify --target-dir` 指向这份副本；
  但每个臂仍然从零编译 `harness`：`build_arm` 会 touch 导出树的每个文件（base 臂也不例外），cargo 因此永远
  不会复用副本里已有的构建；`copy_build_directory` 又把 harness crate 自身的库和二进制指纹过滤掉了（还有
  cargo 新构建布局下 harness-bridge 的单元）。现在 base 臂会按 cargo 记录的输入（`debug/harness.d` 与各单元
  的 `out/*.d`）对齐 target 目录里的构建，把内容相同的输入时间压到 target 输出之前，所以即便检出切换过分支导致
  mtime 变新也能复用；如果 crate 从 `rust/` 之外 include 的文件（`CHANGELOG.md`、`install.sh` 等）有变化，
  就不再对齐并重置 harness 指纹强制重编；候选臂仍按 base 臂的文件时间构建。复制时会保留 harness 的库、二进制、
  build-script 单元以及 `harness-bridge` 的库（新旧两种 cargo target 布局都处理），并照旧先拿 cargo 的锁。
  没有削弱任何检查：两个臂都仍要构建出真实二进制并比较其 sha256。新增的两个回归测试把一个预先构建好的复制
  target 交给 reverify，断言 base 的 sha256 被复用、而改动被 include 的外部文件仍会触发重编。
- **超时的 hook 自己作答，完不成的闸门会拒绝。**
  工具把迟到的 hook 当作没有作答的 hook——Claude Code 会说那个 hook「没有及时回答，所以这次动作没有被
  检查」，然后照常执行动作。现在 harness 有自己的钟：预算是 harness 写进工具自己文件里的那个超时，对程序
  或锁的等待都在它那里被切断，答案到期时仍在干活的 hook 由第二个线程替它作答。闸门拒绝它没能权衡的操作
  （「没有权衡任何东西：没有绊线、没有授权、没有批准」），不设闸门的事件放行并说明什么没有记下，
  每次超时都写进日志，`harness doctor` 会显示。`harness hook auto`（借用适配器给它写的是 30 秒）在
  这 30 秒内作答；`HARNESS_NOW` 钉住的时钟是回放，那里 hook 只结束真正挂起的等待。
  （[#518](https://github.com/Danceiny/harness/issues/518)）
- **分支合并之后，任务只对自己的改动负责，不再算上别人在这期间合入的改动。** <!-- cli fix own-change-after-merge -->
  工作进了默认分支以后，任务开始以来合入的一切都像是它自己的改动，由此要求的检查、评审和演练也都算到它头上。
  有个任务只改了 5 个文件，合并两分钟后就要对 291 个文件负责。现在它只对自己的提交在合并前那一刻比默认分支多出来的
  内容负责，每个合并请求都算，压缩合入的也算。哪些提交是它自己的，由这个检出的 git 日志和任务名下记录的运行说明；
  说明不了时，仍和以前一样，从任务开始以来的所有改动都算。
  若能确认工作区干净、仅快进同步过远端默认分支，`reviewed` 会跳过评审并说明原因（#407）。
- **多个仓库的待批请求可以当作一份编号清单来答复。** <!-- cli feature numbered-approval-list -->
  可信宿主用 `harness auth codex-list` 读出所有仓库的待决请求：每项有编号、仓库、请求编号、保存的动作和自己的绑定值，
  以及当前可用的确认入口和关闭入口的原因。人选择的选项只由宿主用 `harness auth codex-reply-list` 提交；Agent 会话不能运行。
  按清单编号回读会分别显示每项的状态（`pending`、`approved`、`used`、`expired`）、下一步，以及工具回报后的原动作结果。
  动作已变、已过期或已答复的选项会被拒绝，过期、重排或重复的清单不会误批任何一项；聊天里没有清单编号的纯编号回复不绑定任何请求
  （→ [跨仓库的编号清单](docs/authorization.zh-CN.md#跨仓库的编号清单561)）。
- **无法确认工作进程身份时保留并行任务的执行位置。** <!-- cli fix lane-unknown-worker -->
  进程启动时间缺失或无法读取时，任务列表会说明原因。此时停止操作会保留原记录，直到能核实进程身份或确认进程已退出。
- **显示并安全回收孤立的 MCP stdio 实例（Refs [#637](https://github.com/Danceiny/harness/issues/637)）。**
  `harness resource mcp [--service <name>] [--json]` 跨进程列出每个存活的 MCP stdio 实例及其 RSS/CPU、父进程、归属
  （`harness` 或 `external`）、判断依据和脱敏后的参数；冗余实例组会说明来源和处理办法。合法的并行会话以及活跃、
  共享或归属不明的进程绝不会被停止。`harness mcp relay -- <服务端>` 记录启动回执后 exec，stdio 原样保留；`--apply`
  在宽限期（默认 10m）之后幂等地回收由 harness 管理的孤立实例，外部管理的实例只做诊断。PID 复用由租约的启动记号区分。
- **会话简报现在会问一次 OpenViking，并显示命中（Refs [#260](https://github.com/Danceiny/harness/issues/260)）。** <!-- cli feature brief-openviking-recall -->
  两种简报模式在会话开始时各自发一次搜索，带任务标题、目标和项目 id，最多等 500 毫秒，把最多 `recall_limit` 条命中
  作为一条 `Recall:` 行放在本地 `Remember:` 行之后；本地行已有的不重复，`recall_in_brief = false` 不发请求，
  服务器慢或停机时简报保持原样。`harness doctor` 和 `harness integrate openviking` 里的 OpenViking 检查改为往返：
  提交一条带唯一标记 `harness-probe-…` 的事实、搜它，标记搜不回来就失败，因此「健康但不存数据」的服务器不再通过。
  在替身服务器与 3 条合成任务上测过（有召回 3/3 需要的记忆显示、无召回 2/3；本地重复 0；服务器挂起时简报仍出现，
  p95 默认 995 毫秒 / 精简 546 毫秒）；没有可用真实 OpenViking 服务器，所以真实召回质量与是否保留仍待定。

- **在临时主目录里工作的会话，把 stop 闸门指向这个主目录（Refs [#454](https://github.com/Danceiny/harness/issues/454)）。** <!-- cli fix gate-home-pointer -->
  在已接入 harness 的检出里，带着非默认 `HARNESS_HOME` 和会话运行的命令会写一个按检出的指针
  （`<repo>/.harness/local/gate-home/<session>.json`，被忽略）和所指主目录里的绑定
  （`<engineer home>/gate-home/<checkout>/<session>.json`）。stop hook 跑在 Agent 的长驻进程里、
  那里没有 `HARNESS_HOME`，当绑定一致、且所指主目录是真实的工程师主目录、又不是（也不在）默认
  `~/.harness`、检出目录或仓库的 git 目录里时，就读指针指向的主目录；别的项目、别的会话或伪造的
  指针都会被拒绝。hook 自己的环境里有 `HARNESS_HOME` 或没有指针时，默认行为不变；阴性回答会说
  明闸门读了哪个主目录以及原因（→ [stop 闸门与会话自己的主目录](docs/configuration.zh-CN.md#stop-闸门与会话自己的主目录)）。
- **回答单个问题后，不再要求接手无关任务。** 明确要求推进队列时，仍会推荐当前可执行的工作。未来回访、仅规划和待核验事项单独列明。交接里的任务编号不再被当成 Git 提交。同轮复查认得消息已关联的同仓其他工作区任务，仍须在答复目录重新取证。每项等待决定的操作可以引用原任务各自的待批记录，不改变授权。

- **工作台标明排队任务的下一步。** 可以看到何时复查、共用哪个执行入口，以及哪些事项需要先核验再派工。

- **`scripts/release-local.sh` 的 Linux 部分可以不用 `/tmp` 做基目录，并且两个 musl 二进制已在有内存上限的 scope 里真实构建并校验。** <!-- cli feature release-local-remote-dir -->
  `--linux-dir <dir>`（或 `RELEASE_LOCAL_REMOTE_DIR`，默认 `/tmp`）指定主机上 `release-local.XXXXXX` 工作目录建在哪里，适合感染扫描会把 `/tmp` 里的可执行文件当成感染、或 `/tmp` 不可写的主机；基目录不存在时会创建并保留，结束时只删除它下面的
  `release-local.*` 目录，带空格的路径会被正确引用。两个 musl 二进制（`x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`）已由
  `scripts/release-local-remote.sh` 从 main 0.2.19 在一台 Ubuntu 24.04 x86_64 主机（4 核）上以默认的两个 cargo 任务构建完成，构建跑在 `systemd-run` 的 scope 里（`MemoryMax=6000M`、`MemorySwapMax=4G`）：x86_64 用时 29 分 29 秒，aarch64 用时 31 分 42 秒（合计 62 分钟），cgroup 峰值 4.14 GB（3.85 GiB）且没有 OOM，x86_64 二进制的 version 输出为 "harness 0.2.19"，
  `readelf -h` 对两个二进制分别报告 X86-64 和 AArch64。远端脚本现在会在 `MemAvailable` 低于 4 GB 加每个 cargo 任务 1 GB 时拒绝开始：
  单个 rustc 曾用掉 3.2 GB 并在 swap 已满的主机上被 OOM 杀掉，也在最后一个 crate 完成前于 4.3 GB 的 cgroup 上限里用到 4.33 GB。请用空闲主机构建，不要用生产主机；共享主机上给构建加 cgroup 上限（`MemoryMax`）。
- **Before / After 实测改用表格展示。**
  `harness report --pr` 把数字印成表格，一行一个指标，两列数字可以一眼对比；读者需要的其余信息——怎么复测、
  凭什么可信、适用范围到哪——写在表格下方。`harness report lint --pr body.md` 认表格，检查与它取代的旧清单
  一样：字段齐全、单位齐全、增益声明要有可比基线、证据要在别的机器上也能打开。表格之前的拉取请求照样通过；
  拉取请求模板、实测留档文档和 playbook 都写明了该写哪种形式。
- **只有已登记的 `desktop` 通道才能从 app 推进任务验收（Refs [#552](https://github.com/Danceiny/harness/issues/552)）。** <!-- desktop fix accept-desktop-channel -->
  登记了 `phone` 或聊天桥等其他通道也会被拒绝（退出码 4），并提示运行 `harness auth channel desktop`。
  未登记时验收清单会直接给出这条命令；手机端只读查看验收清单，拿不到 revision 和逐项写操作；任务已关闭、
  目录不符或任务/代码在展示后变化时，拒绝并要求刷新重看。
- **`harness task new` 和 `harness task edit` 在被 200 字符上限截断理由时会说明（#460）。**
  `--why-important` 和 `--why-urgent` 由 `util::one_line` 保留 200 字符，截的是**末尾**，于是一条长理由会丢掉结尾的那个从句——写明这项工作为谁解开阻塞的那句。原先和现在存进 `task.json` 的都是截断后的文本，而命令只报告一次平常的成功。现在被截断时，命令会点名标志、原长、保留了多少，以及 harness 从末尾丢了多少字符，并提示完整内容可以写进 `--goal`。未超限（正好 200 字符也算）不提示。上限没有改动，存储的字符串保持原样，也不新增字段，旧记录照常加载和往返。
- **前端实验现在按随机种子的交错顺序配对复测，并补齐内存、磁盘与失败分类计量（Refs #534）。** `experiments/layerfs-frontend/paired.py` 让每一对的首个 arm 逐轮交替，按 `--seed` 打乱各对轮次顺序；每 0.5 秒采样主机压力、每 1.0 秒采样本轮进程树 RSS（基线到峰值，共享页重复计数），分列每棵树逻辑与分配大小和整机剩余空间变化（共享主机归因标未知），并把每个 arm 归为导入失败、超时、产物错误或其他。`paired_report.py` 只输出允许列表字段并证明两种顺序都跑过；中位数只在成功样本达到 5 个时出现。2026-12-30 的一次复测（种子 5334，2 轮 × 3 对，Mac 与 Linux，每台主机 12 个 arm 全部 ok）记录在 `mac-paired.json` 与 `linux-paired.json`；不声称加速、分位数或节省量。

- **CONTRIBUTING 不再叫打标签的人把条目折进带日期的小节。** <!-- docs fix contributing-fold-guidance -->
  #440 曾加入一条规则：发版提交与打标签之间合入的工作要折进带日期的小节，日期按打标签时刻重定，并在
  标题加 `<!-- refolded N -->` 标记；而 `nothing_was_added_to_the_newest_release_after_it_was_dated`
  拒绝的正是这种做法。现在两种语言都按测试的口径写：发版提交之后的条目留在 `[Unreleased]`，记给
  下一个版本；带日期的小节是发版提交当时带的内容；改标题字符串过不了这项检查。

- **`PATH` 上的 `harness` 比当前 checkout 旧时，会话会得到提示（Refs [#456](https://github.com/Danceiny/harness/issues/456)）。** <!-- cli feature stale-binary-notice -->
  会话简报多出一行：两个版本号，以及 checkout 的 `CHANGELOG.md` 说此后合入了哪些内容，免得会话把旧二进制的行为当成现在的行为来报告。比较离线进行（`rust/Cargo.toml` 对比 `harness version`）；没有 harness checkout、`PATH` 上没有 harness、版本相同或 `PATH` 上的更新时都不出声。`harness doctor` 写明 `PATH` 上的二进制、它的版本，以及它来自发布 tag 还是某次构建。

- **两次只在脚本内层 argv 上不同的运行，不再被当成同一次检查一红一绿。** <!-- evidence inner-argv-458 -->
  `harness prove -- sh scratch/red-then-green.sh` 只记下外层命令、提交和干净工作树，脚本里面跑了什么一个字没有——于是带 `cargo test -q`（会压掉按名称引用所需的逐测试行）的一次和不带的一次看起来一模一样，`harness upkeep` 把它们报成同一次检查在同一提交上时过时不过。记录现在带 `argv`：其 shell 行、make 目标、package 脚本或脚本所运行每条命令的完整词列表，脚本不论在仓库内还是仓库外都会读。`harness evidence show` 以 `argv:` / `argv[n]:` 行打印，`--json` 也带该字段；`upkeep` 会比较它，只在这里不同的两次运行因此可区分。普通单条命令不写 `argv` 键，更早的记录照旧可读。若按名称引用找不到，且某次通过的运行内层 argv 带 `-q` / `--quiet` / `--silent`，拒绝消息会指出该标志可能压掉逐测试行——但仍拒绝该引用，检查不放宽。(#458)
- **租约和作业记录完整的任务编号。** <!-- cli fix resource-task-id -->
  `harness lease add --task` 和 `harness resource run --task` 在登记租约或启动作业前先解析缩写。找不到任务或匹配多个任务时拒绝操作。
  这样，完成检查能看到未归还的租约，同一任务的作业也会计入同一份预算。
- **测试失败后也清理该组的临时文件。** <!-- test gate-part-scratch -->
  每组测试在本轮运行目录下拥有独立的临时目录，清理时不触碰其他运行的文件。

- **回答问题时可以引用历史合并记录。** 未关联任务的问答中，单独引用带 GitHub 链接的 PR 合并状态无需另建交付任务。声称自己执行了合并时仍须提供证据。

- **同一检出里的任务按所属会话检查消息和审批。** 建任务时已有的未跟踪文件保持原样时不再单独触发构建。编辑或暂存这些文件后恢复检查。

- **查看审批列表或主动打开简报时核对 GitHub 合并状态。** 外部已合并的请求退出待批列表，保留核对记录，不记为人工授权。查询失败时仍待批。

- **LayerFS 实验补齐后端进程退出/失联时的归属核对、清理拒绝、不可恢复内容清单与租约续期（Refs [#536](https://github.com/Danceiny/harness/issues/536)）。** `experiments/layerfs-frontend/crash.py` 在真实 LayerFS 2.0.1 宿主机挂载上对守护进程分别 SIGSTOP（挂载仍在、无响应）与 SIGKILL（进程退出）后验证：挂载外记录的归属经挂载表、后端工作区列表与分支头交叉核对，确认不了归属就拒绝写入与清理并保留现场；持久提交仍可从 Store 读回；未提交的尾写按相对路径列入不可恢复清单，不静默丢失；挂载路径探测一律走独立子进程加超时隔离，故障路径不递归扫描挂载点。租约账本（`harness lease` 的实验等价物）在过半后续期并验证兄弟任务租约与内容不受影响，过期干净租约释放卸载、过期脏租约保留并记录原因。Mac 与 Linux 各跑一次，脱敏记录见 `mac-crash.json` 与 `linux-crash.json`；产品内 `harness lease` 未改动，不声称产品集成或性能收益。

## [0.2.20] - 2026-12-30
- **用 `harness doctor --features` 核对功能开关（Refs #692）。**
  安装后的命令可直接读取当前工程师和项目的生效配置，结果不含原文。普通健康检查继续核查宿主接线。
- **个人纠正与失败后通过的检查默认生成本地候选（Refs #692）。**
  下次简报标出未确认候选。重复纠正自动转为记忆时只写本地。明确关闭后，MCP 同样不能写入候选。
- **项目简报默认提示按需规划（Refs #692）。**
  影响后续工作的决策可记录为计划。登记计划才触发独立复核，关闭提示不解除已有复核要求。
- **项目默认记录工具放行原因（Refs #692）。**
  默认保留 30 天，容量上限 5 MB。省略命令参数和输出，尊重原有关闭选择和授权判定。
- **新增会话快照在节省空间时默认压缩（Refs #692）。**
  逐字节复核压缩结果，保留宿主原件和已有快照。设置 HARNESS_ARCHIVE_TRANSCRIPTS=0 可保留原格式。
- **初始化项目后，从下一次提问起自动积累本地记忆（Refs #692）。**
  新装与升级采用同一默认值。重装会保留明确暂停的选择，禁止收件箱保存正文也会停用采集。
- **本人可回看收件箱截断前的原话（Refs #692）。**
  按工作树隔离的加密档案保留作者、修订和原文。仅限本人终端查看，不会自动上传。
- **原文可设置保留天数，也可逐条撤回（Refs #692）。**
  本地原件默认保留至撤回。设置期限后按批清理过期来源。暂停期间仍可撤回，旧建议随之失效，重投也无法恢复。
- **Claude Code 安装和刷新时均接入结构化回答（Refs #692）。**
  两类提问工具共用一个钩子。宿主提供稳定调用编号时，重投的用户选择和手写回答只记一次。
- **新会话可提示多次决策中反复出现的检查项（Refs #692）。**
  用较晚的决策检验早期问题模式。复现后才给出一条预设建议，连续 30 天没有新提问则停止提示。回放无需调用模型。
- **后台中断后可继续归档待处理原文（Refs #692）。**
  并发唤醒合并处理。回读归档回执后才移除待处理副本，损坏文件留待恢复，后续新问题仍可入库。
- **组织模式默认按有效授权投递和发布（Refs #692）。**
  省略开关时自动处理。显式关闭、采集范围、角色检查与独立验证仍然有效。组织配置失效时停止采集。
- **可查看实际运行模式与积压，无需读取原文（Refs #692）。**
  状态命令区分本地、组织与暂停模式，并单列旧配置留下的待发记录。
- **`HARNESS_GOLDEN_JOBS` 直接指定并发数，8 的上限只对另外两个来源生效（Refs #14）。**
  宿主的 `HARNESS_RESOURCE_JOBS` 预算和机器核数各自上限 8——再多的话，每多一个 worker 带来的收益还不够它复制
  一个座位的开销；而 `HARNESS_GOLDEN_JOBS` 就是那个数本身，不受任何上限约束。0.2.17 那条写得像三个来源都受
  8 的上限，其实只约束两个。
- **同一二进制的拒绝会去读语料的用例 id，一条都不重放就能把两种矛盾区分开（Refs #14）。**
  编译结果与 base 逐字节相同的候选不可能改变任何一条已记录的用例，所以声明了预期变更本身就是矛盾——但两种
  矛盾并不相同，而语料就在手边可以区分：这次拒绝直接读用例文件，语料里确有的 id 记为「已声明且未变化」，
  语料里没有的记为「未知」，并在理由里点名是哪些。这条路径上 `total` 和 `same` 保持为零，因为没有任何用例
  运行过，理由会说明哪些计数有意义，而不是留给读者自己去除。文件读不出来时，对任何 id 都不下断言。
  临时根现在也是整轮运行只定一次，探测也包括在内，所以探测和清扫 `/tmp` 都不再落在每个 world 的路径上。

## [0.2.19] - 2026-12-30 <!-- refolded 2 -->
- **在 macOS 上稳定识别 Harness 自身进程。**
  即使系统偶尔只返回截短的进程名，同一个运行中的 CLI 也能保持一致的名称。

- **Orca 工作台安装与插件同版的 CLI。**
  安装时校验工作台专用 CLI 的版本，保留全局 CLI 和 Agent 配置。

- **项目关系按成员授权同步，由目标项目接单。**
  关系记录保留版本与环境，检查点补充线索。不同来源可共用一项修复，分别等待和验收。

- **重复任务共用执行入口，保留各自验收。** 用 `harness govern enable` 开启[本地治理](docs/governance.zh-CN.md)。按批清点历史会话，遗漏的请求单独登记。简报和经验可追溯、可撤销。删除过期证据前需另行确认范围。

- **工作台可以查看和撤销整理。** 桌面与 Orca 共用本地记录，可查合并依据、预览证据保留清单，或把一条历史待办转入执行队列。

- **在你最后一条消息的同一秒里、比它更早建的 worktree，不再被算作会话自己建的。**
  那条消息的时间原先只记到秒，同一秒里稍早建的 worktree 会被当成之后建的，会话结束时被删掉。现在 harness 按文件系统记录时间的精度记下这一刻。
- **在 Orca 里单独发出的答复现在算数，哪怕 Orca 在它前面附了自己的上下文（Refs [#404](https://github.com/Danceiny/harness/issues/404)）。**
  #404 的两次修复都把客户端上下文读成「标签完整的块」（`<environment_context>…</environment_context>`）。Orca 用 `[Orca: ` 标出自己的行，
  把它引用的其它内容——条目标题、PR 标题、记忆笔记、文件——夹在一行 `<` 和一行等宽的 `>` 之间。这些都不是块，于是写在它后面的单独一条
  `approve R-…` 被拒为「不是单独一条消息」，2026-12-29 负责人对 `R-20261229-12630c` 的答复就没有生效。现在 Orca 的上下文按客户端附加内容读取：
  它自己的行、挂在这些行下面的块，别的都不算。只认 harness 已知的那几种提示：Orca 也用同样的标记说明消息来自队友，这一行和任何未列出的行都会让答复被拒。块比它引用的文字里最长的一串 `>` 更宽，所以被引用的文字关不掉自己的块，也写不出块外的答复。
  答复仍须独占最后一行、前面有一个空行，负责人自己多敲一个字仍然不算。Orca 自己的行会被读成「团队规则」（「Check it there before acting, and read a PR's state and checks」），
  于是答复生效之后归档被卡住、告诉席位的那句提示也丢了；现在 hook 读出的答复按它本来的决定归档，也不再叫席位去找什么团队规则。当天会话记录里的原样消息是一条用例，塞进块里各个位置的伪造答复是另一条。
- **从 Claude 桌面应用里派出去的 worker，不再被当成你会话的一部分。** <!-- cli fix worker-apart-from-session -->
  `harness delegate` 和 `harness drive` 原先把应用给当前会话设的变量全部交给 `claude`：会话 ID、收件箱令牌、你的账号、应用自己的开关。`claude` 因此以为自己在应用里，不理会你设置里的服务地址，把你的令牌发到了应用的地址，结果被拒绝。现在这些变量都不再传，你自己设的照样传（→ [委派](docs/concepts.zh-CN.md#模型分层委派与驱动)）。通道原先只去掉其中四个，现在和 `harness session distill` 都用同一份名单。会话的 `CLAUDE_CODE_EFFORT_LEVEL` 也不再决定 worker 想得多深。

- **harness 不再往你自己的 `CLAUDE_ENV_FILE` 脚本里写东西。** <!-- cli fix env-file-is-yours -->
  Claude Code 用这个名字给 harness 的 hook 一个会话自己的文件，用来写 `export HARNESS_SESSION=…`。在 Codex 等工具里，它是你自己导出的脚本，而 harness 每次开会话都往里追加这一行。现在只写会话自己的文件。脚本里留下的这些行可以删掉：它们记的会话都已经结束了。

- **从过去的会话里提炼出值得记住的。** `harness session distill` 让 scribe 角色的模型读会话摘录，提出教训和记忆；留不留由你用 `harness session keep` 决定。发出去的是你说的话和每轮的结论，从不发原文，看起来像机密的先去掉，并且只在你同意之后发，同意只对那一份文本有效。每条提议必须引用会话原话，否则丢弃。`harness session show <id> --digest` 显示将要发出的内容（→ [过去的会话](docs/sessions.zh-CN.md#提炼出值得记住的)）。

- **过去的会话可以转成任务。** `harness task new "<标题>" --from-session <id>` 用旧会话里没做完的事建任务：交接写明来自哪个会话；没写 `--goal` 时，目标取会话的第一句需求，并去掉看起来像机密的内容。`harness session show` 会给出这条命令，会话属于别的仓库时连 `-C` 一起写好（→ [过去的会话](docs/sessions.zh-CN.md#转成任务)）。

- **装 harness 之前做过的事，也归到 harness 名下。** `harness session import` 找出本机十个 Agent 工具留下的会话（Claude Code、Codex、Qoder、Trae CLI、WorkBuddy、Cursor、dsh、ZCode、Grok Build、Hermes），归到各自的仓库，并链接原文，工具删掉它那份之后仍然在。`harness session list` 查找，`harness session show` 给出接着做的办法，`harness session forget` 删掉。安装脚本会数出有多少并给出命令：不会自动收进来，内容也不会发往任何地方。`harness gc` 现在让会话记录和原文留得一样久，以前 30 天就删；`harness gc --all` 覆盖所有项目。它报告的回收空间不再计入别处还有链接的文件，例如工具还没删掉的原文（→ [过去的会话](docs/sessions.zh-CN.md)）。

- **会话不再把你自己建的工作树和容器算作它的。** 执行 `git worktree add` 或 `docker compose up -d` 之后，harness 会登记这条命令新建的东西，并在会话结束时删除。以前只要晚于会话开始就算这个会话新建的：你自己建的工作树和容器，会话的命令发现它已经在那里，也会登记下来，随会话一起删除；隔了几周再接着做的会话，还会把别人在这期间建好的登记到自己名下。现在只有在命令运行期间新建的才算；git 说没有建成时，那个位置上的工作树不算（→ [租约与回收](docs/concepts.zh-CN.md#租约与回收)）。

- **team 测试里有五处等待,放弃时现在会说出自己最后看到了什么。** <!-- test team-waits-say-what-they-saw -->
  `rust/tests/team.rs` 有三个测试在同一个辅助函数上超时:`a_named_service_is_reached_by_named_members_only`
  等名册、`asks_and_replies_cross_machines_even_without_the_server` 等回复,以及
  `progress_announcements_and_messages_reach_the_team` 的几处公告等待。它们只说「等过了<某某>」,
  而等到有人去读这句话时,它看着的那个沙盒早就没了——**所以那些红一条都用不上**。新增的 `until_seen`
  会把它最后读到的状态一并报出来。在名册那处用一个不可能满足的条件两个方向都探过:
  改动前是 `waited for the roster`,改动后是 `waited for the roster. last saw: ""`。
  `unit tests: 2177 of 2177; parts: 126, 0 failed`。
  - *这不是在声称*修好了任何东西。这里没有诊断出任何竞争,也没有关掉任何一个;概率还是原来那个。
    它只让下一次变红值得一读。
  - *这不是在声称*这一族已经弄清楚了。在这台机器上,改动前整轮文件 40 轮红 1 次,改动后 45 轮一次没红,
    而按那个概率这两个数都说明不了什么:**大约 40 轮红一次的东西,45 轮全绿是寻常事**。
  - *这不是在声称*文件里另外十六处等待。它们仍然只说等过了什么;在一处等待真的失败之前,
    转换它对读者没有任何价值,所以留着,等哪一处失败了再说。
- **安装 harness 的实验现在要连 `HOME` 一起搬，不只是 `HARNESS_HOME`，安装器自己的测试也被守住了。**
  `HARNESS_HOME` 只搬工程师主目录：Agent 工具挂在 `HOME` 下面，所以只设 `HARNESS_HOME` 的安装照样会写真实的
  `~/.claude`——八个钩子、一个技能、一段 `CLAUDE.md`——而且 harness 随后会拒绝把自己撤下来，那是人的动作。
  `AGENTS.md` 原本开的药方就是只设 `HARNESS_HOME`，一个会话照做之后正好落进去，并且撤不回来。
- **`tests/release-local.sh` 只读它自己的桩变量,门禁的 `verify` 作业因此能在 runner 上通过。** <!-- test release-local-ignores-the-runner -->
  夹具里的 `source_job` 会回退到环境里的 `GITHUB_REF`、`GITHUB_REF_TYPE`、`GITHUB_REF_NAME` 和 `GITHUB_SHA`,
  而 GitHub 在每个作业上都会设这四个。于是在 runner 上,抽出来的 `source` 作业拿着 runner 真实的提交和 ref,
  跑在一个两者都没有的沙箱仓库里:`fatal: Not a valid object name <sha>^{commit}`,作业的快速失败也就没能点出
  测试等着的那个工作流文件。现在的覆盖名是 `STUB_REF`、`STUB_REF_TYPE`、`STUB_REF_NAME`、`STUB_SHA`,
  不再从别处读。
  - *这不是在声称*这个测试对产品的判断有错。`release.yml` 一字未动,变的是夹具放进来哪个环境。
  - *这不是在声称*这是 `main` 上唯一的红。它是让 `verify (Linux)` 在 `main` 以及任何从它拉出的分支上退出 1 的那一个。
- **Harness Desktop v0.0.1 在 Mac 上可直接安装。** <!-- desktop feature desktop-release-channel -->
  Apple 芯片和 Intel 各有一份 DMG，内置 CLI，附 SHA-256 校验值。桌面版独立编号。
- **在 Orca 侧边栏独立使用工作台。** <!-- desktop feature orca-desk -->
  打开 Harness 即可查看需要你处理的事、展开项目进展、追溯依据和参与团队协作。插件直接调用 CLI。Harness Tools 可单独安装兼容的 CLI，保留全局配置。
- **`make verify` 的 `fmt` 部分在 `main` 上是红的**，点名 `rust/tests/distribution.rs`——它不在
  `scripts/fmt-debt.txt` 里，却有 44 行格式差异。现在按那个部分自己给出的那条命令格式化好了。
- 当 Codex 的聊天钩子在当前位置没有启用的信任记录时，审批提示会引导用户到 `/hooks` 审阅。已登记的表单仍可使用。
- **契约 hold 只告诉人怎么「仅此一次」地批准它。** 那条消息只写了 `approve <ID:R> once`，而聊天
  答复其实也接受 `always`（`auth::MODES`）。契约被改宽会挡住这个检出里的每一个任务，所以它唯一
  宣传的那种答法，恰恰是下次还得再答一遍的那种；现在两种都写出来。
- **发版可以在本机 Mac 和一台 Linux 主机上构建并发布，不再等 GitHub-hosted runner。** <!-- cli feature release-local -->
  `scripts/release-local.sh <commit>` 执行工作流 `what is released` 的检查（完整 ID、在 `main` 上、
  `v<Cargo 版本>` 尚未打标签、`check-patch.py`、分发测试），在本机构建两个 macOS 二进制（arm64 原生；
  x86_64 用临时 sysroot 里的 `x86_64-apple-darwin` rust-std 交叉编译并在 Rosetta 下启动；检查 `lipo`
  和 `codesign --verify --strict`），通过 ssh 在 `--linux-host` 或 `$RELEASE_LINUX_HOST` 指定的主机上构建两个
  musl Linux 二进制（只用 `/tmp/release-local.*` 目录，结束时删除），按 `release.yml` 相同的格式打包
  归档、`.sha256` 和 `SHA256SUMS`；除非指定 `--no-publish` 或 `--dry-run`，还会用 `scripts/release-tag.sh`
  生成同样的发布子提交，用维护者自己的凭据推标签，并用与工作流共用的 `scripts/release-publish.sh`
  （上一版本说明逻辑）创建 release。工作目录里已校验的归档会被复用。`release.yml` 的 `what is released`
  在派发提交与 `origin/main` 的 `.github/workflows` 不同时立即失败（工作流令牌推标签会因缺少 `workflows`
  权限被拒），并给出用 `main` 的 ID 重新派发或改用本脚本两条路；它的 `release` job 调用共享脚本，
  已存在 release 的标签推送不再构建任何东西。
- **从用户原始提问中学习的单机试点。** <!-- cli feature question-distillation-pilot -->
  [试点](docs/question-distillation/pilot.zh-CN.md)逐次保留问题和决策现场，以独立案例验证查证方法，
  分权发布建议，并在撤回时停用依赖版本。采集默认关闭。
- **从用户提问与反问中蒸馏团队能力的设计方案。** <!-- docs question-distillation -->
  [方案](docs/question-distillation/README.zh-CN.md)涵盖原话与完整决策链的保存、分级授权与撤回、
  知识库、记忆和技能的异步更新，以及离线 RSI 与团队对照评测。列出 14 个验收场景，运行时行为不变。
- **内存测试现在让那个 shell 自己说出它最终持有了多少。** <!-- test memory-test-says-what-the-shell-holds -->
  `a_shortage_of_memory_names_the_task_whose_processes_hold_the_most` 在 #644 合并提交的 macOS 机器上红了:
  那个本该持有约 21 MB 的 shell 被测成 1,101,824 字节,而且 `unmeasured: false`,失败信息里只有这个读数。
  **两种截然不同的毛病长成同一个样子**——要么 shell 根本没把数据装进去,要么度量在少报——而那条消息分不开它们。
  现在 shell 会打印自己持有的字节数,测试在度量之前先读这一行,**如果 shell 什么都没装,就在那里失败并报出这个数**;
  读数本身失败时也会带上它。在这台 Linux 机器上,同一个 shell 三轮都持有 21,950,464 字节,所以前提在这里是成立的。
  两个方向都探过:让 shell 什么都不装时,`the shell holds 0 bytes, so there is nothing to measure`;恢复后转绿。
  `unit tests: 2137 of 2137; parts: 125, 0 failed`。
  - *这不是在声称* macOS 那次失败已经修好,或者它的原因已经知道。度量本身一个字都没改。
    这只让下一次 macOS 变红能说出是测试的哪一半出了问题。
  - *这不是在声称* macOS 那个读数是错的。它可能对一个什么都没装的 shell 报得完全正确。
    **那正是这一行要回答的问题,而它在这台机器上回答不了。**
- **Intel Mac 上不再少算进程占用的内存。**
  在 Intel 的 macOS 15 上，系统报告的内存占用会漏掉只剩一个进程映射的写时复制内存，例如 shell 里的大变量：20 MB 只报出不到 1 MB。现在 `harness gc` 和内存紧张提醒会把它算进去。
- **「建仓不持串行锁就报错」那道护栏只盖住了两个建仓入口中的一个。** `util` 的测试夹具自带一个跑
  `git` 的辅助函数，于是绕了过去：有四个用例不持锁就从进程级 `PATH` 上读 `git`，而另一个用例会往那里
  放一个永不应答的 `git`。现在这个辅助函数也要求持锁、且不再丢弃 git 的退出码，四个用例都把锁取上了
  （#638、#645）。
- **强推护栏原本把「git 没吭声」读成「这个分支不受保护」,现在会保护它。** `is_protected` 通过 `Context::git`
  去问远端的默认分支,而那个函数把「git 没有及时回答」压成空答案——空答案又读作「不是默认分支」。于是在一个
  默认分支不在工程师清单里的仓库上(比如 `trunk` 或 `develop`),只要 git 超过三秒,`git push --force origin
  trunk` 就一声不响地放行。现在它改读 `Context::answer`——那个函数自己的文档就写着超时意味着「什么都不知道」
  ——并在 git 回答之前保护该分支。同样的沉默下,裸的强推本来就会被拦住,点名的那种并不更安全。
  两个方向都探过:旧读法红、这个读法绿。`unit tests: 2132 of 2132; parts: 124, 0 failed`。
  - *这不是在声称* `Context::git` 的其余调用方都没问题。其它每一处仍然把超时读成空答案,每一处都是自己的问题;
    这里只改了强推护栏这一个。
  - *这不是在声称*慢 git 从此无害。git 慢的时候护栏会多问几次,而这正是一个不可撤销的动作该倒向的方向,这是代价。
- 已登记的 Codex 宿主可展示完整的拦截命令。审批优先留在当前客户端，并提示聊天格式错误和重试期限。
- **`harness --help` 漏了 `desktop-team`，两个新测试文件清空环境却没把耐心传下去。** 两处在 `main`
  上都是红的：`docs` 要求总览与命令行一致，`gate_git_config` 要求凡调用 `.env_clear()` 的测试都要
  设上 `HARNESS_PATIENCE`。现在总览把这个桌面入口列在 bridges 一节、紧挨 `hook`，两个文件也把耐心
  传下去了。
- **`harness brief` 不再把每个租约占着的目录整个读一遍。** 它只需要说出有几个租约到期，却为此把每个租约占着的
  目录逐个文件加总大小，而每个会话都以它开头。在一台繁忙的 Mac 上，一个有 3823 个文件的检出登记为租约后，
  它从半秒变成 20 秒。检查任务还占着什么时也是这样，`harness gc` 和 `harness doctor` 查看没到期的租约时也是。
  现在只有要显示大小的地方才去加总。

- **门禁死掉以后，不会再因为它的 pid 发给了别的程序而一直占着位置槽位。** 槽位原来只认号码。有一台机器上，
  一个两天前就没了的门禁还占着两个槽位中的一个：它的号码发给了一个桌面程序，这个仓库其余的门禁只能挤剩下的
  那一个。现在持有者会写下自己和门禁各自的启动时间，号码相同而启动时间不同的，就是别人。旧版 harness 写的条目
  不用人手修：在取得槽位之后才启动的进程，不会是取得它的那个；与它的门禁同号的进程组，只在取得槽位后的一天内算数。
  `harness resource run` 的排队有同样的问题，而且更重：一个在排队时被杀掉的任务，只要号码还被别的程序用着，就会
  排在这台机器后来所有任务的前面。运行中检查的声明也一样，最长到它的超时为止。系统说不出进程启动时间时，仍然只看号码。
  harness 被杀掉以后还在跑的门禁照旧占着自己的槽位；新的是，它再启动的 harness 也算在这个槽位里，以前会去等自己的
  门禁占着的那个槽位，或者多占一个。

- **工作树里有新文件就会保留，哪怕 git 设置成不显示新文件。** 用户的 git 配置里有 `status.showUntrackedFiles = no` 时，
  `git status` 会把含有未 `git add` 的文件的工作树说成干净的。于是会话结束、`harness gc` 和 `harness lease release`
  会把工作树连同文件一起删掉，`git worktree remove` 也不阻拦。现在不管 git 设置成显示什么，新文件都会让工作树留下。
  归还时也会重新说明有多少被忽略的路径随工作树一起删除，这个设置原来会让这句话消失。

- **在串行锁之外建起来的测试仓库，现在会自己说出来。** 今天那四个「单独跑快而稳、挤在一起就红」的
  用例里有三个是同一个形状：持锁的一侧改了进程级的东西——首先是 `PATH`——而不取锁的一侧去读它。
  `testutil::repository` 现在要求持锁。所有调用方本来就持着，所以对它们什么都没变；下一个则会当场
  以自己的话失败，而不是四轮里红一次、还红在别的事情上。
- **Agent 工具终止 hook 时，已经开始的写入会先写完；登记的租约再多，也不再拖慢 hook（H3）。**
  一个主目录里留着 22 个临时文件，名字形如 `.leases.json.6720227d.61925.tmp`，内容几乎都是完整的：进程在改名之前被终止，里面的改动没有生效。
  其中 10 个是租约登记表，各丢了一条登记，有 7 条由后来的 hook 补上。hook 超过时限就会被 Agent 工具终止；而它超时，是因为每条租约都要单独启动一次 `ps`：
  登记了 150 条租约时，一条后台命令之后的 hook 在一台繁忙的 Mac 上要 28 到 43 秒，时限只有 10 秒。现在只问一次，一次问全部。
  SIGTERM、SIGINT 和 SIGHUP 会等到改名完成；登记或归还租约时，还会等到 journal 记下这一条。`ps` 没有回答时（例如 macOS 上，Codex 运行命令的沙箱里启动不了它），
  harness 说明不能确定，并保留租约；以前这会当成进程已经不在，可能删掉仍在运行的进程的租约。SIGKILL 仍会留下文件，而 Codex 直接发 SIGKILL：写入进程已经不在、文件超过一小时的，由 `harness gc` 删除，
  `harness gc --auto` 不删（→ [概念](docs/concepts.zh-CN.md#租约与回收)）。
- **已经开始的任务可以换到干活的检出。** 任务建在主检出、活在工作树里干时，别人在此期间合进来的、在主检出里没提交的，原来都算到它头上：
  一个真实例子算进了两千多个文件，任务关不掉。现在在工作树里运行 `harness task move --here`，任务就在那里检查，从它的分支离开默认分支的
  那个提交算起。它不能用来绕过检查：只能换到同一个仓库的检出，不接受任何人填的提交；原来从哪里算起，整份留在任务记录里；可能属于它自己、
  却不再计入的文件和提交会被点名，并且要写理由（`--why`）。交接、`harness dod check` 和 `harness done` 都会显示换过。你所在的检出不是任务
  检查的地方时，`harness task focus`、`harness dod check` 和停止被拒时的提示现在都会说明（[怎么用](docs/concepts.zh-CN.md#任务)）。

## [0.2.18] - 2026-12-29 <!-- refolded 5 -->
- **审计的 hold 没法靠重查解除。** `held(recheck)` 用日期、进程和 `util::now().timestamp_micros()`
  拼出新一次审计的 id——可 `util::now` 在 harness 里一律截到整秒，于是同一秒内的两次重查带着同一个
  id，第二次被当成第一次、一条检查都没跑，hold 就留在那里。`HARNESS_NOW` 钉住时钟时，一轮里只有
  第一次重查真的跑过。现在用一个计数把它们区分开
  （[#640](https://github.com/Danceiny/harness/issues/640)）。
- **关闭 `harness team publish` 后，进度摘要一定会撤回。**
  团队监听正在准备的摘要，原先可能顶掉发件箱里的撤回；晚到的摘要也可能让它重新出现。
  现在准备和撤回依次进行，接收方只保留最新的一条。
- **门禁里的两个测试不再受机器上其他活动影响而失败。** 内存测试原先持有 20 MB 重复字符，在 macOS 运行器上只量到 1 到 8 MB；现在改用随机字节。推送测试原先在取得环境锁之前建仓库，别的测试换上的假 git 可能让仓库没建成。
- **一个护栏用例的 fixture 是在别的用例占着进程级 `PATH` 时建起来的。** `main` 上的 `make verify`
  四轮红三轮：强推护栏对默认分支不触发，因为 fixture 交回的仓库根本没有 `.git`。有个用例会把一个
  **永不回答的 `git`** 放在 `PATH` 首位，并持着串行锁；而 `fixture()` 在拿那把锁之前就跑 `git init`，
  撞上它、等满超时，退出码还被丢弃了。现在 fixture 在锁内建仓库，`testutil::repository` 也不再
  丢弃 git 的退出码。
- **那个「刚盖完戳就去读」的 team 测试现在会等戳盖稳,而且它的两处等待都会说出自己看见了什么。**
  `progress_announcements_and_messages_reach_the_team` 在这个文件的七个测试一起跑时(门禁正是这样跑的)
  大约三四轮就红一次,单独跑则每次都过。背后是两个各自独立的竞争,这次只解决其中一个。
  - *陈旧那一步,这次修了。* 让一名成员停下,并不会把它早一刻发布的东西收回:一份仍在途中的摘要会在测试
    改完 `summaries/cy.json` 之后落进读取方的 home、把 `generated_at` 换回新的,于是下一行读到的摘要根本
    不陈旧。现在这一步会反复盖戳直到读到一致,断言的性质没变:盖着 2020 的摘要就是陈旧。
  - *撤回那一步,这次没修。* `team publish off` 之后,读取方本应只剩两个来源;大约八轮里有一轮它一直是三个,
    而且那第三个不会消失——被撤回成员的 `bob.json` 原封不动地留在那儿,`generated_at` 还是最初那个,整段等待
    期间都在。那处等待现在会报出它最后读到的内容,而不是只说 `waited for the withdrawal`。在门禁真实的预算下,
    它要耗十分钟才变红。
  - *这不是在声称*第一种情况是产品缺陷:把发送方停下之前发布的摘要送达是对的,竞争属于测试本身。第二种看起来
    像产品缺陷——撤回之后摘要仍在——但我只是报告,没有诊断。
  - *这不是在声称*这两个竞争是新出现的。用 `origin/main` 上的那份文件、把挂起预算临时降到 25 秒好让挂起自己
    说出名字,24 轮的结果是 17 绿、4 轮红在陈旧断言、3 轮红在撤回。本分支的门禁:`unit tests: 2093 of 2093; parts: 118, 0 failed`。

- **编码 playbook 加了一行，而它的黄金用例没有重录。** `main` 上的 `make verify` 因此是红的：
  `report/playbook-show` 录的正是 `harness playbook coding` 的输出，那条关于 `| tail` 的反模式
  改变了它。那一行是从未提交的工作区被扫进一个不相干的提交、没经过门禁就进的 `main`。
- **一条 v0.2.18 没有带的条目站在了它已定日期的小节里。** 加它的分支横跨了这次发版，合并把它那条
  未发布的条目放进了 `## [0.2.18] - 2026-12-29`，读起来就像那个版本发布过它。`main` 上的
  `make verify` 因此是红的。已挪回 `[Unreleased]`，工作所在的地方。
- **复杂任务共用一份[计划](docs/planning.zh-CN.md)（[#611](https://github.com/Danceiny/harness/issues/611)）。** 换宿主后可查当前决定与验收项。规则变化后要重新独立复核，单纯更新进度不影响复核结论。项目可按需开启规划提示。
- **编码 playbook 点名了那个会藏东西的管道。** 它在同一天里让三件各自独立的事出了问题：一次合并的
  输出被 `| tail -3` 读，于是第二个冲突文件没被看见、标记原样提交；`harness prove` 把
  `exit 7 | tail` 封成通过，因为管道的退出码是最后一段的
  （[#472](https://github.com/Danceiny/harness/issues/472)）；以及一轮被 pipe 进 `tail` 的门禁，
  明明有一个环节红了却以 0 结束。
- **提交进去的未解完的合并，门禁现在会抓住。** 一个 v0.2.18 的发版分支把 `<<<<<<< HEAD` 和
  `>>>>>>> origin/main` 留在 `CHANGELOG.md` 里提交并推了上去。原有三项发版冲突检查读的是文件的
  **结构**——小节、标题、某个已定日期的小节收了哪些条目——而冲突块不属于其中任何一种，于是三项全都
  放行了。门禁现在扫描每一个被跟踪文件里那两种带尖括号的标记，它们不会有别的含义。`=======`
  故意不查：一行等号在 Markdown 里是标题的下划线。
- **管道后面失败的命令被封存成一次通过的运行。** `harness prove -- sh -c 'exit 7'` 封出 `FAIL(7)`；
  同一个失败写成 `exit 7 | tail` 却封出 `PASS`，因为按 POSIX 规则管道的退出码是最后一段的。判定本身
  不变——记录现在说清这个 0 从哪来：`meta.json` 多一个 `pipeline`，单行回执写作
  `PASS(last of pipe)`。这是从命令文本读出来的，不问机器：向壳要 `pipefail` 在 dash（Debian 和
  Ubuntu 上的 `/bin/sh`）上是空操作，而改用 bash 会让同一条命令在两台机器上封出不同的判定（#472）。
- **测试手册点名了那种什么都证明不了的「被拒绝」。** 一个把「命令失败了」当成「命令按我想的理由拒绝了」的测试,
  遇到一个理由完全不相干的拒绝也照样通过:我自己就有一个测试收下了因为设了 `CLAUDECODE` 而产生的退出码,
  而那个退出码对它点名要守的名册一个字都没说。手册的反面清单现在多了一条 `A refusal counted as the expected
  one → assert the reason it gives, not that it failed`,紧挨着它的孪生条目「空结果被当成不存在的证明」。
  页面仍在 6000 字节上限之内,两个方向都验过:我最初写的长版本是 6058 字节,`docs` 跑成 36 过 1 failed;
  5998 字节时是 37 过 0 failed。整轮门禁:`unit tests: 2061 of 2061; parts: 117, 0 failed`。
  - *这不是在声称*这行字是白加的。页面原本是 5998/6000,必须砍掉一行,被砍的那行在 PR 正文里逐字列出:
    `Weakening an assertion, adding a retry or a skip to pass → fix the cause or report red`,它的规则在同一页
    上另有两处(第 8 步和检查清单)。
- **cleanup 命令失败的租约,一旦已无物可还,就会被归还。** `harness lease add --cleanup …` 在归还时
  只跑那条命令:命令失败,租约就一直握到过期,哪怕它看守的目录早就不在了。按这种方式登记的门禁
  worktree 被手工删掉之后,`gc` 会一直打印 `KEPT worktree …: cleanup … failed`、一个字节也不回收,
  而同一份清单上它已经写着 `gone`。现在对 `path` 和 `worktree` 两种租约,cleanup 失败之后会多问一句
  ——东西还在吗——不在就归还,并说明原因:`cleanup command failed, and nothing is there to give back`。
  两个方向都探过:把这条回退关掉是红的,打开是绿的,而目录还在的租约在同一个测试里依旧被拒绝。
  `unit tests: 2062 of 2062; parts: 117, 0 failed`。
  - *这不是在声称*进程或容器租约有任何改变:那两种「还在不在」不是文件系统能定的事,这次一行没动。
    也不是说 harness 会代替 cleanup 去删东西:只要路径还在,命令失败就依旧握着租约。
- **点名你要动的文件，并不能阻止别人在你跑门禁的时候把你的 PR 合掉。** 一个会话点名了
  `rust/tests/team.rs`、正在为自己那个 PR 跑门禁，另一个会话把那个 PR 合了，于是前者剩下的六分钟
  花在一个已经有定论的问题上。昨天加的那条约定现在要求连 PR 号一起点名，并且别人点过名的 PR
  留给它的作者去合。
- **golden 的归一化把检出的父目录写成了 `<REPO>`，于是门禁结果取决于检出在磁盘上的位置。**
  `support::repo_dir` 从 `CARGO_MANIFEST_DIR` 往上走了两层，而它是 `<checkout>/rust`，一层就已经是检出，
  第二层是装着检出的那个目录。从 `/home/user/harness` 看那是 `/home/user`，从不出现在用例输出里，
  所以不花代价；从 `/tmp/<name>` 这样的检出看那是 `/tmp`，而 leases 的用例写的是 `$ROOT/tmp` 下的
  字面路径：`<ROOT>/tmp/wt` 被归一化成 `<ROOT><REPO>/wt`，十八个里红了五个，就在 `main` 上。
  是一个会话按这里昨天新增的「给门禁一个自己的 worktree」把 worktree 开在那里时撞到的。两头都探过：
  `/home/user/harness` 修前修后都是 13/13，`/tmp/g1` 修前 13/18、修后 13/13。
  - *这不是在声称* `<REPO>` 此前没被用到。它只是被绑到了一个没有任何用例会写到的目录上，
    所以直到某个检出的父目录恰好是用例会写到的目录，才有人注意到。
- **新 worktree 里的第一次门禁运行是一次构建，拿它当基线会凭空造出一个「改进」。** 这里刚加的
  「门禁跑在自己的 worktree 里」那条规则正好制造了这个陷阱：第一次运行会在任何 part 开始前先构建，
  这笔开销由 wall clock 承担、任何 part 的时长里都看不到。2026-12-29 四核实测：349 秒那次里有 104 秒
  是构建，之后三次 263、256、261 秒只有 10 秒。一个对门禁 part 的重排，以第一次为基线看像是快了
  93 秒、27%，以第二次为基线则毫无作用——因为门禁本来就已经打包到完美切分的 96%。那个重排没有开 PR。
  `CONTRIBUTING.md` 现在写明计时要从第二次运行开始。
- 发布前会核对变更记录的比较范围，确保从上一已发布版本开始，避免重复列出此前的 PR。
- **何时给信息、何时控制，写成了方法，并附上量出来的结果。** [新的一页](docs/context.zh-CN.md)说明哪些步骤保留审批（撤不回来的，
  或者一做就影响到别人的），哪些看结果，已有的审批怎么处理，其余的该告诉动手的人什么，以及怎么知道给够了；`harness playbook context` 是 Agent
  干活时读的一页纸短版。写什么由两组实验决定，题目是一位负责人的真实决定。给席位一页项目背景，多对 0.9 个百分点（CTX-01，90% 区间
  −9.3 到 +12.0）；把负责人以前定过的事全列出来，多对 5.0 个（CTX-02，−12.5 到 +22.5；换更强的模型是 −6.7）。两样都没到事先定的线，
  所以都没有做成 harness 的功能。在没有先例的 17 题上，那份清单多对了 7.4 个（+1.5 到 +14.7），只能当线索，算不上结论。
- **动有人正在用的真实数据之前，Agent 被要求先问，有备份也一样。** `authorization` 手册以前写着，试过恢复就可以继续。现在只要数据还有人在用，
  就先问（`data-loss`）：等恢复好，用的人已经碰到坏的了。没人在用的数据照旧。harness 自己会拦什么没有变：脚本改了哪些数据，它
  [看不到](docs/authorization.zh-CN.md#它拦不住什么)；直接敲给数据库的语句，它也不是每条都认得。
- **任务没写为什么做，会在动手前被点名。** [某个仓库](https://github.com/Danceiny/gotry/pull/735)八天里开了 34 个任务，写了为什么做的
  只有 16 个。现在 `harness brief` 会给出手上任务的理由：先看目标，没有就看它为什么重要或紧急，再没有就用它所属任务的理由。除了标题什么都没写时
  会直接写明，并且要负责人的原话，不要编的理由。`harness delegate` 的工单带上同一条理由；没有理由时，让席位选更容易撤回的做法。工单还
  要求回复里多写一行 `CHOSE`：工单没说清、席位自己定了什么。契约和技能说明在新建任务的地方给出 `--goal "<why>"`；写了目标就算说明了为什么
  重要，只把标题重复一遍的不算。
- **同一个错误又来了，不一定是缺一道检查。** 先问犯错的人当时看不看得到那条规则。以前 `harness lesson add --same`、会话简报和 `harness retro` 一上来就要求
  加检查。现在，如果当时看不到，就先把规则写到开工时会读到的地方；说明文字不管用，才做成检查。
- **`harness task new` 之后的提示，对不是手上那件的任务会带上编号。** `harness dod list -t` 也一样。以前 `harness task edit --why-important`、
  `harness dod add` 和 `harness task due` 的提示不带编号，给一件只是排了队的任务照着敲，理由、验收项和截止时间会记到另一件上。
- **被移出的成员无论从哪一头得知都会被拒,测试不再强求其中一种。**
  `tests/team.rs::a_named_service_is_reached_by_named_members_only` 最后一步让一台已被移出的机器
  再开一次转发,并要求它退出码为 0。两种结果都是这个测试得名的那条性质:枢纽会拒绝它;而当移出
  传到这台机器自己那份名册上之后,`team use` 根本不会开端口就先拒绝,说
  `team: this machine is no longer on the roster`。哪一种先发生是这个测试管不着的竞争,所以它在 CI
  上是绿的,在移出先落地的容器上连红 3 次。现在最后一步两种都接受,而「被移出的成员读到了服务」
  仍然是失败。`unit tests: 2053 of 2053; parts: 115, 0 failed`。
  - *这不是在声称*产品改了:`rust/src` 一行未动,`team::live_roster` 的拒绝正是这个测试得名的行为。
    也没有确立 CI 为什么在 `921d56b9` 转红而同样的测试代码在 `3d53135d` 是绿的;在这台机器上它两个
    提交都红,所以决定它的时机不是那次合并。
- **团队网络规划记下了三台真机上的一次运行（Refs [#549](https://github.com/Danceiny/harness/issues/549)）。**
  [docs/team-network-plan.zh-CN.md](docs/team-network-plan.zh-CN.md#分期) 写明了在不同网络的机器之间跑通了哪些，以及哪些检查还没有运行。
- **两个会话相隔数小时修了同样的两个缺陷，各自都花掉一整轮门禁。** `tools.rs` 里的裸 `TempDir` 被修了
  两次（#591、#597），git 对 UTC 的两种拼法也被修了两次（#598、#601）；每一对里都有一个被丢弃。
  `CONTRIBUTING.md` 现在要求会话点名自己要开始动的文件或测试、不必等回复，并且不碰别人点过名的。
- **门禁跑在会话还在使用的检出里，测的是那个会话之后做的事。** `make verify` 在会话随后不断切分支、
  合并的那个工作副本里对 `main` 启动，报红在
  `changelog::nothing_was_added_to_the_newest_release_after_it_was_dated`；同一棵树重跑该检查是绿的。
  那个检查读 git 历史（`git show <dated>:<file>`），本就不是树的纯函数。`CONTRIBUTING.md` 现在写明
  门禁要跑在自己的 worktree 里。那个红不是 main 的，也没有从那次运行里得出任何结论。
- **`harness gc` 在磁盘之外，也说明归还了多少内存和处理器。** 两个遗留程序占着 2.8 GB 内存和 14 个核里的 7.2 个，而回答里只有磁盘。
  现在，登记过的进程和它下面的所有进程在停止前一刻测量，回答统计确实已经结束的部分：`Reclaimed 1.1 GB of disk, 2.8 GB of
  memory and 7.2 cores.` 只写测到的数字，`at least` 表示还有更多。几个进程共享的内存只算一次，macOS 和 Linux 都是如此
  （[怎么算](docs/concepts.zh-CN.md#租约与回收)）。`harness gc --dry-run` 用同样的方式说明将会归还多少，并点名会保留的东西和原因。
  总数里的磁盘是确实腾出来的：会话记录和清理命令删掉的算在内，没能删掉的不算。
- **资源吃紧的提醒也包括内存。** 内存用到 90%（`[resources] memory_percent`，设为 0 关闭）时，下一次发消息会提醒一次，并指出登记的进程
  占用最多的任务。提醒里的核数现在在 macOS 上也是半秒内的实测值，以前用的是 `ps` 给出的最长一分钟的平均值。
- **小团队的各台机器可以通过一张网络协作（Refs [#549](https://github.com/Danceiny/harness/issues/549)）。**
  `harness team server` 和 `harness team join` 搭起带签名名单的 EasyTier 覆盖网络。成员之间可以互发请示、进展汇总、
  公告、消息并移交任务，能直连时直连，否则经过加密的离线邮箱。共享追问依据和指定的服务也走这张网络。
  见 [docs/team-network.zh-CN.md](docs/team-network.zh-CN.md)。
- **同一组里还有另一个测试会红,而且不是上面那个。** 上面那条 home 修复之后,那个三秒复现组合仍有
  2 轮(共 6 轮)红在 `task_recall::tests::a_bridge_answering_with_more_than_a_pipeful_is_not_killed_for_it`
  上;它不在 home 普查的范围里,因为它根本不写 journal。整库单进程跑了两轮、每轮 2024 个全过,没有出现它。
  *这不是在声称*原因、频率,也不是在声称它属于并发问题:写下来只是为了让下一次单进程全绿不被读成
  「单进程从此确定」。
- **在桌面端验收清单里验收并关闭任务（Refs #552）。**
  可以逐项确认或豁免、运行检查、补交接记录，全部检查通过后关闭任务。
- **桌面版自动核对关联任务的 GitHub 状态。** 拉取请求合并、议题完成后，结合本地验收结果同步任务状态。

- **git 对 UTC 有两种拼法，上游遍历现在读时刻而不是拼法。** `evolve::queue` 向 git 要 `%cI` 并原样留着字符串。
  git 2.43 写成 `2026-12-20T04:00:00+00:00`，新版 git 写成 `…Z`，于是
  `evolve::queue::tests::the_upstream_walk_reports_a_merge_that_resolved_a_pin`
  在一台机器上红、在 CI 上绿——在发现它之前那个提交上，本机 2/2 红，CI 绿。比拼法更糟的是：这些字符串
  用 `>` 比较来找最新的提交，而偏移量是按数字排而不是按时刻排，于是 `04:00+08:00` 会被读成比
  `04:00+00:00` 更新，实际却早一小时。现在用 `util::parse_iso` 解析、再用 `util::iso` 写回——
  本项目写时刻的那一种写法——两件事一并解决。

- **git 没有回答时，harness 不再把当前检出认成另一个。** 机器负载过高时，`git` 会超过时限。harness 原来就把目录当成不在任何仓库里，
  什么也不说，退出码还是 0：`harness lease add` 登记的租约没有任务，`harness done` 接受了放宽后的 `.harness/project.toml`，同一个
  审批请求被提交两次。现在检出直接从 git 自己的文件里读出来，`ls` 之前的 hook 一次 `git` 也不启动。文件和 `git` 都说不出来时，
  命令以退出码 1 结束，并说明 `cannot tell which checkout … Nothing was done.`
- **在安全软件逐个检查文件的 Mac 上，`make verify` 现在能跑完。**
  在一台 14 核的公司 Mac 上，别的工作已让负载到 35 至 77，这套门禁跑不到头：30 分钟时 133 组里 79 组通过，6 组红了，
  而核心大多闲着。那里新建、打开、改名、删除一个文件，或者启动一个程序，都要等扫描程序放行；14 个进程各跑
  14 个测试，最多有 196 个程序一起排队。在那台机器上量过：同时 14 个程序，每秒能启动 2.4 个；42 个，每秒 6.0 个；
  168 个，每秒 7.1 个，但每个要等 22 秒，而不是 6 秒。所以在装了这类软件的 Mac 上，`scripts/rust-test.sh` 每个核心跑
  两个进程，每个进程同时跑两个测试；别的机器照旧。测试建的文件也少了：临时仓库不再带示例钩子，也不做后台维护；
  `host_102`、`host_104`、`host_105`、`org_x1`、`org_x2` 各自的整套用例只跑一遍，不再每个测试各跑一遍。
  现在负载 32 到 78 时，164 组 23 分钟全部跑完；唯一红的一组是格式检查，涉及本次改动的四个文件，已经改好。
  *这不是在声称*那里总能在 30 分钟内跑完：有一个小时里，对一个小文件做一次操作的中位数是 66 毫秒，那次用了 42 分钟。
- **测试里的时限只用来结束卡死的东西，不再拿来评判产品。**
  `eco_02` 给一次演练 300 秒，而它单独跑就要 137 秒；`judge` 等的那条事实，git 超过半秒没答，harness 就略过；`lanes`
  只给还在往前走的 lane 180 秒。机器一忙，它们没出问题也会红。harness 自己等 git、等另一个 harness 进程手里的锁、等它启动的
  大多数程序时，也有这样的时限，到点就不等答案继续往下走。`HARNESS_PATIENCE=<秒数>` 规定每次至少等多久。门禁把它
  设成 10 分钟；用 `HARNESS_NOW` 固定时钟时也是 10 分钟，因为那个时钟不会走。测试自己的时限现在只结束卡死的东西；
  专门测时限的测试保留原来的时限，并写明这一点。改过的测试都用故意变慢的 git（或它们等的别的程序）
  跑过：改之前失败，改之后通过。
- **测试不再读取运行者自己的 git 配置，谁读了，门禁会指名。**
  `core.hooksPath` 指向一个扫描每次提交的程序时，临时仓库里一次提交要 5.9 秒，不读配置是 1.6 秒；`submodule.recurse`
  还让一套别处都绿的用例变红。原来 97 个测试文件里只有 33 个不读它，现在全都不读。`make verify` 给每一组一份特别的配置，
  哪个 git 读了，就由 git 自己记下来：那一组判红，并列出是哪条命令、由谁启动。*这不是在声称*它看得见所有情况：
  测试如果清空环境并自带主目录，门禁看不到它的 git，不过那个 git 也只读得到系统级的配置。
- **git 太慢、说不清推到哪里的推送，不再悄悄放行。**
  遇到不带分支名的 `git push --force`，护栏会问 git 当前在哪个分支，最多等 3 秒。git 答得慢，就被当成“没有推任何分支”，
  于是在 main 上强推也一声不响地放行了。现在“没等到答案”单独算一种情况：按受保护的分支处理；推到别的远端时，护栏会说明
  它看不出那是谁的仓库。
- **`harness rsi reverify` 改由 git 写出要对比的两份代码。**
  原来是用 `tar` 解开 `git archive`，再逐个更新文件时间。上面那台 Mac 处理本仓库的 3005 个文件要 17 分钟；
  现在由 git 直接写出，用的是目录旁边一份单独的索引，1 秒完成。
- **一条命令打开的文件变少了。**
  原来 harness 每启动一个程序，就为它的每个输入输出各打开一次 `/dev/null`；每生成一个编号，就打开一次 `/dev/urandom`。
  九条日常命令合计的文件操作从 560 次降到 443 次。
- **取一个组织包现在最多等两分钟，与镜像和交换仓库一致。**
  原来只有 30 秒，机器一慢就会说取不到。

## [0.2.17] - 2026-12-29
- **会驱动 journal 写入的测试现在自己持有 home，不会再去弄红别人。**
  `tools::tests::a_declaration_that_the_machine_lacks…` 建的是裸 `TempDir`，而那会让 `HARNESS_HOME`
  停在它原先指的地方——在 `cargo test` 下就是当时持有 `Home` 的那个并发测试。于是它那条 `tool.declare`
  写进了 timeline 测试的机器，时间戳还是真实时钟（`HARNESS_NOW` 也不是它自己的）。一条早于窗口一年的
  记录压掉了开头那行 `no data`，
  `timeline::tests::records_with_different_zones_stand_in_one_order_with_their_sources`
  就为一桩与它无关的缺陷判了红。门禁从来看不见：`scripts/rust-test.sh` 切成 113 个进程跑，而这次碰撞
  需要同一个进程。抓法是在 `journal::log` 里打印写入线程名。双向探过一个 3 秒的组合：修前 3/3 红，
  修后 5/5 绿。用同一个探针扫过整库：1045 个 home 收到写入，**没有一个被两个测试线程写过**，所以它是
  唯一的一个。`testutil::Home` 现在在「该选哪个」的那一行说明了裸 `TempDir` 为什么不行。
- **测试 playbook 写上了「空结果被当成不存在的证据」。** 一夜之间这族问题出现四次：对每行都带时间戳的
  CI 日志跑 `grep -c '^not ok'`（0 命中，而那次失败在第 409 行，由此得出一个险些被采信的错误诊断）；
  退出码取自管道末尾，两次；以及一整套绿测跑在一棵 `git merge` 其实失败了的树上。这一页当时是
  5999/6000 字符，所以这一行是付过账的：开头那句「测试何时算证据」不再重复第 5、7 步已经写全的东西，
  第 6 步也不再重复它下方反模式清单里的那条 mock 规则。两处删减在同一页里都另有出处。5999 → 5976。
- **守则写明 `actor`、`merged_by` 记的是凭据而不是人。** 云会话用仓库所有者的凭据调 GitHub API，
  GitHub 就记成所有者，于是这些字段分不出「人类点击」和「agent 调用」——相关 webhook 把 `actor`
  标为不可信正是此故。2026-12-28 两个会话相隔几小时各栽一次：后一个读到的 `merged_by`，来自前一个
  一秒前用 API 完成的合并。第一次更正只留在某个会话的笔记里，所以第二个会话照样重蹈——因此这次
  把它写在仓库带得走的地方。
- **H3 页写明产品在哪里创建工作树、又在什么时候给它上租约，并有测试看住这份清单（Refs [#14](https://github.com/Danceiny/harness/issues/14)）。**
  `harness gc` 现在会点名当前 checkout 里没有租约覆盖的工作树，这立刻引出页面当时答不上来的问题:harness 自己创建的
  工作树，哪些是登记过的?按 `rust/src` 里测试模块以外的代码数，一共六处，其中的临时树都有租约——但有两处是在
  `git worktree add` 返回**之后**才上租约的:`evolve/mod.rs` 的 `replay_one` 和 `lanes.rs` 的 `lane start`;而
  `correct.rs`、`rsi_seeds.rs` 和 `rsi rollback` 是先上租约，add 失败就归还。页面把六处全列了出来，写清各自创建什么、
  什么时候上租约，并由 `docs.rs` 把这份清单钉到代码上:
  `the_h3_page_names_every_place_the_product_makes_a_worktree` 数这些位置，数目一变、或任一语言的页面不再点名某个会
  创建工作树的文件，就失败。两头都验过:把英文页里的 `evolve/mod.rs` 拿掉，测试说
  `does not name evolve/mod.rs, which makes a worktree`;往 `rust/src` 里加第七处，它说位置变了并把它们打印出来;两样
  都还原后又通过。
  **这不是在声称有什么东西被留下了。** 那两处「后上租约」的窗口夹在同一个进程的两次调用之间，进程外没有测试能看见，
  所以它是一个关于顺序的论证，页面也是这么写的。目前没有任何已知残留是这样产生的，这次改动也没有动一行代码。**它还更正
  了我自己此前的一次清点**:本会话里的一次清点说有五处、点名三处，因为它匹配的是调用周围的提示字符串而不是参数列表，于是
  漏掉了 `correct.rs`、`rsi_seeds.rs` 和 `evolve/mod.rs`——其中两处恰恰是先上租约的那种。Linux 上 `make verify` 为
  `unit tests: 2012 of 2012; parts: 113, 0 failed`。新增的两个测试在 `rust/tests/docs.rs` 里，门禁把它算进 `parts`
  而不是 `unit tests`，所以那个数字不动。

- **`rec-08` replay 判红时现在会说出原因。** `replay.sh` 打印测试摘要时过了一道只保留四种行前缀的筛子，
  而失败用例的 traceback 就在它那行 `not ok -` 后面，于是被整段筛掉；失败分支的 `tail -40` 顶替不了它——
  靠前的失败离末尾比任何固定行数都远。2026-12-28 在 CI 上实测：`not ok` 在第 409 行，摘要在第 453 行，
  `tail -40` 差 4 行够不着，于是 `rec_08` 在 macOS 上红了，而原因整份日志里都没有（`Traceback` 0 次、
  `AssertionError` 0 次）。在本机 Linux 上把一个靠前的用例改失败即可复现，**所以它从来不是平台专有的**。
  失败分支改为打印整份文件。双向探过：修复前原因出现 0 次，修复后 2 次。

- **CI 在 main 上的 macOS 结果可能滞后数小时，这件事现在写下来了（Refs [#14](https://github.com/Danceiny/harness/issues/14)）。**
  macOS 作业在 main 上一次只跑一个、只让最新的提交排队，这是和另一种做法比较过的：每个提交都跑时，60 次里有
  但它的代价没有写在任何地方。被挤出排队位的提交会被取消，于是在合并间隔
  约六分钟、而该作业需要 32 到 60 分钟的日子里，main 上会出现连着一串提交**一个都没有**拿到完成的 macOS 结果——而那
  正是当天唯一一个真实产品缺陷唯一看得见的平台。所有者接受这个滞后；改变的是 `CONTRIBUTING.md` 和工作流现在
  写明：`cancelled` 的 macOS 检查既不是通过也不是红，以及合并一个 PR 之前要读它自己已完成的检查。这不是在声称
  覆盖率提高了：没有任何东西因此跑得更勤，只有 macOS 才有的缺陷仍然可能无声地进入 main。同一个挤占还会让整个
  run 在五个 Linux 作业全绿时读作 `cancelled`——当天有四个 main 提交就是这样——所以指引里补了一条：main 上
  要读作业，不要读 run。而且两边拿到答案的机会并不对称：PR 的并发组是它自己的 ref，每个 PR 各有一个排队位，
  而所有 main 提交共用一个。所以 PR 上那个答案来得更早，是合并前该读的那一个。
  2026-12-28 实测：main 上最近 100 次完成的 CI run 里，46 次 `cancelled`、29 次失败、25 次通过。
  **这条记录里有一句是错的，而它错的方式才是该留下的部分。** 原话是「main 最近十个提交一个都没跑完」。
  当晚重新量：最近十五个提交里七个有已完成的绿 macOS 检查，四个 `cancelled`，一个失败，一个没有 run，
  两个还在跑。第一次读数，是在其中好几个 run 还在飞的时候取的——**此刻已完成多少，不等于最终会完成多少。**
  `CONTRIBUTING.md` 现在把这个区分写在数字旁边，因为数字会过时，区分不会。
  PR 自己那次 macOS 检查，是最早能拿到的那一次；main 上的也会完成，只是更慢、也更常被取消。

  也不要为了「更新」去推 PR 的 head 分支：那会造一个新提交，GitHub 随即开新一轮、并取消正在等的那一轮，
  答案于是落在一个没人在合的 head 上。合并本来什么都不用推——它读的是 PR 自己的 head——所以只有 GitHub
  报出它解不开的冲突时才推。这一条是第二次才学会的：macOS 检查读到已完成且绿，然后把 `main` 并进分支，
  然后在 `mergeable_state: unstable`（GitHub 在说还有检查没完成）时合了。

- **每个会话都会加载的文本，不再教人用证据 id 代替运行打印出来的东西（Refs [#14](https://github.com/Danceiny/harness/issues/14)）。**
  `rust/data/skill/SKILL.md` 原本这样讲 `harness prove`：*「打印一个证据 id：引用它，而不是贴日志。」*
  而 id 命名的那条记录只活在产生它的那台机器上。把它引给一个读不到那台机器的人——写进 PR、issue、交接——它就只是
  一个编号；而在会话结束就归还的机器上，那条记录很快哪里都不在了。今天就有好几个会话正是这么做的，写在 PR 正文里，
  没有任何读者能取回其中任何一个 id。这句现在是*「引用它，连同那一行结果，而不是用它代替」*——保住了原意（别贴整份
  日志），去掉了错的那半。有一个检查守着它：必载文本里不得出现 `instead of pasting`、`instead of the log`、
  `rather than pasting`。这是在预算内改写（改完还剩 48 个字符），不是新增规则，也没有让任何一条原本取不到的记录变得可取。

- **合并丢掉一条变更日志条目，应该是一个发现，而不是一次安静的通过（见 [#14](https://github.com/Danceiny/harness/issues/14)）。**
  这个仓库原有的每一道变更日志检查问的都是「有没有不该在这儿的东西」——同一条写了两遍、
  条目跑进了带日期的小节、两种语言对不上。没有一道在问「有没有该在而不在的东西」。
  把某一侧整份取过来的合并解法——用脚本去解那两个变更日志冲突时就是这么干的——会丢掉另一侧的条目，
  而留下的文件三道检查全过：没有重复，没有放进带日期的小节，而且因为两种语言丢的是同一行，
  两个文件彼此还是对得上的。于是改动发布出去，变更日志里什么都没有，而 CONTRIBUTING.md 要求有。
  `nothing_a_merge_joined_is_lost_from_the_changelog`（`rust/tests/changelog.rs`）对工作区所站的那次合并
  问另一个问题：合并还在解决时是 `HEAD` 和 `MERGE_HEAD`，已经提交后是 `HEAD` 的两个父提交——
  用的是 #570 教会这个文件去找的那些提交，不是第二套找法。一个条目靠行首的**加粗标题**来认，
  满足三条时才报：它在某一侧的 `[Unreleased]` 下出现过、在合并后的文件里哪儿都找不到、
  而且在合并基线的文件里本来也没有。第一条放过发版——发版是把条目挪进带日期的小节，不是弄丢它。
  最后一条才让这道检查可用：两侧原本都有、合并之后没有了的条目，是有人写下的一次删改，
  因为解冲突不会删掉一行两侧都没有碰过的内容。
  实测，Linux，2026-12-28。在 `main` 最近 500 次合并上，不带合并基线这一条时，`CHANGELOG.md` 报 25 个提交，
  `CHANGELOG.zh-CN.md` 报 25 个；加上之后分别是 2 个和 3 个。被滤掉的那 23 个是同一回事：某一侧把条目改写了，
  旧标题此后每一次合并 `main` 都会再「丢」一次。英文剩下的 2 个里，有一个是**已经发布出去的真丢失**：
  `ee706e2d` 把「Preview old Cargo test executables separately.」从两个文件里都丢掉了，
  而 `--cold-tests` 今天就在二进制的命令行上，变更日志里却没有任何一行。这次改动没有把它补回来：
  那是对变更日志的另一次改动，不是这一次。
  反向探针，在本仓库自己的历史上跑的：指向 `ee706e2d` 时，这道检查两种语言都报出了那一条并点名了两个父提交，
  把那一条补回去之后两种语言都安静。真正的 `git clone --depth 1` 会被拒绝而不是作答：
  浅克隆的边界提交被嫁接成没有父提交，合并在那里读起来就是一次普通提交，这道检查会在什么都没比对的情况下通过。
  **这次没有证明的事。** 在最要紧的那种情况下，它分不出有意删除和误删——另一侧在这次合并里刚加的条目，
  被解冲突的人有意拿掉时，和被解法弄丢长得一模一样；出路是先把带着这一行的合并提交掉，再用单独一次提交删掉它。
  解冲突时改写标题出于同样的原因会被读成丢失，实测频率是每个文件每 500 次合并一次。用加粗标题匹配，
  对「标题还在、正文被改坏了」一无所知；没有加粗标题的条目是按整行文字匹配的，那里换行重排就会被读成丢失。
  在合并之上再写一个提交，`HEAD` 就不再是合并，这道检查也就不再过问。这里不扫历史：
  `ee706e2d` 上的那次丢失是一次性探针找到的，不是门禁找到的。章鱼式合并代码读得了但没有测试，
  被扫的 500 次里本仓库一次都没有。

- **本机时钟比它已经写下的记录还早时，后写的内容会被先写的内容悄悄盖掉（Refs [#14](https://github.com/Danceiny/harness/issues/14)）。**
  `peer.rs` 把本机时钟当成「两条记录谁更新」的判准，四处都这么做：`apply` 先把对方的时间戳砍到本机时钟
  （`item.stamp.at.min(now)`），再拿这个砍过的值去和自己存着的、没砍过的时间戳相比；`refresh` 只要记录自己说的
  时间按这个时钟「不可信」，就把这次改动记成 `now`；删除也记成 `now`。在一台时钟比自己已写下的内容还早的机器上
  ——跑快之后被校正、从快照恢复，或者在单元测试里被另一个测试的 `HARNESS_NOW` 钉住——这三处给出的时间都*早于*
  被替换的那条记录。于是对面拒收更新的记录，删除也传不过去，两台机器从此不再一致：没有报错，没有提示，`taken: 0`。
  当两个时间塌成同一个值时，胜负由 `rev` 决定，而 `rev` 是内容的摘要，于是哪一次编辑活下来取决于它的正文。
  第四处正是让前三处所依据的那句注释变成假话的地方：`refresh` 第一次见到一条记录时，原样采信它自己的 `updated`，
  于是一个声称写于公元 3000 年的文件就以公元 3000 年坐在索引里，此后任何诚实的编辑都赢不过它，永远如此。这在
  `main` 上本来就成立——它不是顺着同一个 bug 找出来的，而是给修复找反例时撞上的。
  现在由记录自己说的写入时间来判定，本机时钟只约束*留下来*的值——第一次见到时也一样，不只是对方发来的——
  所以跑得很快的时钟确实不会在索引里留下一个谁也追不上的时间；任何时间戳都不会写成等于或早于它所替换的那个。
  四个测试分别覆盖这四处；把任何一行改回去，对应的那个测试就会失败。
  这次修**到不了**的地方，与其留着不说，不如写下来。`memory` 只记录写入的那一秒，不记毫秒，所以同一条记录在同一秒内的
  两次改动带着同一个时间，于是 `rev`（正文的摘要）较大的那条在两台机器上都赢。它们会一致；一致在哪一条是任意的。
  `docs/concepts.md` 原来两种语言都无条件地承诺「同一条记录以较新的改动为准」；现在它写的是产品真正做得到的，
  并由 `two_changes_inside_one_second_agree_but_not_on_who_was_later` 恰好断言这一点，不多断言。`records`/`apply` 增加了私有的 `records_at`/`apply_at`，把时钟作为参数传入，这样测试
  不必去设 `HARNESS_NOW`——那是进程级的，会把和它并行跑的每个测试的时钟一起钉住。
  **这里没有证实的是：** 门禁在 CI 上因 `peer::tests::of_two_changes_the_later_one_stays` 变红
  （run 52376947456、job 162007295272、main `fc088526`）。那个测试确实会看到被钉住的时钟——在它所在分片的 12 次
  插桩运行里抓到 148 次——而手动让 `apply` 期间的时钟慢一小时，能一字不差地复现那次的输出。但两者从未在一次
  未施加干预的运行里同时抓到：按现状跑了 155 次这个测试（单独跑所在分片 20 次、同时开四份分片 20 次、
  和那些会钉住时钟的测试放在一起 100 次、在完整的八分片门禁压力下 15 次），一次都没红。也就是说，
  这次 CI 失败除了最后一步，每一步都有实测支撑。`HARNESS_NOW` 在 26 个文件里共 98 处被钉住，所以这对任何读真实
  时钟的测试都是隐患，不只是 `peer`；这一点本次没有修。
- **`--cold-tests` 那条被合并弄丢的变更日志，补回来了（Refs [#14](https://github.com/Danceiny/harness/issues/14)）。**
  `resource reclaim --cold-tests` 就在二进制的命令行上（`rust/command-line.txt:215`），并且随 0.2.16 发了出去——
  而 0.2.16 的小节是 2026-12-28 20:01 UTC 才定的日期，远在这项工作落地之后。它的条目从来没到过那里：同一天
  04:51 UTC 的合并 `ee706e2d` 在解两份变更日志时取了没有它的那一侧，**而没有任何检查发现**——现有的检查只问
  条目是否重复、是否漏进了带日期的小节，**从不问有没有少掉一条**。原话按合并自己的父提交 `20438556` 原样补回：
  *「单独预览旧 Cargo 测试程序。新增 `--cold-tests`，核对 Cargo 构建记录、已合入的关联工作区、进程占用和构建锁，
  再回收 debug 测试程序。」*
  它放在 `[Unreleased]` 下，而不是放进发出它的那个 0.2.16 小节，因为带日期的小节一旦定下就不再改动。所以下个版本
  里新的是**记录**，不是功能。这不是在声称修好了那次合并，也没有加任何能抓住下一次的检查。

- **把任务之前的运行摆到一边的那条拒绝会说出理由，这条规则也有了测试（见 [#435](https://github.com/Danceiny/harness/issues/435)）。**
  `claims::attestation` 在 `meta.started` 早于 `task.created` 时把被引用的运行摆到一边，理由写的是
  `ran before this task existed`。这个理由读者在哪里都找不到：`docs/` 里没有，`rust/data/` 里没有，
  `attestation` 的文档注释里也没有——而它两边的规则都解释过：Agent 自己说的不算依据，没过的运行什么都支撑不了，
  跟在红运行后面的拒绝要点名那次运行而不是引文（#435）。于是这条拒绝只告诉读者被摆到一边的是什么，
  至于为什么值得付出重跑的代价，要他自己猜。2026-12-28 就付了一次：一个会话在与头一次运行完全相同的树上
  重跑了 294.8 秒的 `make verify`，只因为头一次运行开始时还没有建任务记录。两次返回的都是
  `unit tests: 2003 of 2003; parts: 113, 0 failed`。规则本身没改。拒绝现在写的是
  `ran before this task existed: its result was already in hand when the item was written, so the item could have been
  written to fit it`；同一个理由也写进了 `attestation` 的文档注释，和 `docs/fundamentals.md`
  「签收」那张表里，就挺在代码中紧挨着它的那条失败运行规则旁边。规则也有了测试：
  `claims::tests::a_run_that_started_before_the_task_existed_is_set_aside_and_says_why` 先录一次绿的、并非「不管干什么都会过」的运行，
  隔一秒再建第二个任务，然后守住：拿前一次运行去给后一个任务签收会被拒绝，并且拒绝里带着理由——
  不带引文时是如此，引用运行自己输出里的原话时也是如此（该点名的是运行，不是引文）。两条必须站着的腿也守住了：
  记录建立之后跑的同一条命令照收，而那次更早的运行仍然能给它当时所属的任务签收。
  **这不是在声称这条规则是对的。** 带来这个改动的 PR 把这个问题提给了 owner，没有用代码替他回答。
  已经查清的：一次运行会记下 `head` 和 `dirty`，所以「同一棵树」是能表达的——`upkeep::comparable`
  已经把它写成 `dirty == Some(false) && !head.is_empty()`——但只对干净且已提交的树成立，而任务进行中的树通常不是；
  另外，Definition of Done 的条目自己没有时间（`at` 在签收之前一直是空的，`dod add` 也不写 history），
  所以今天记录里能做锚点的只有 `task.created`。没有查清的：这条规则在真实使用中多久触发一次，
  其中多少次摆到一边的其实是立得住的运行，以及改成同一棵树的规则后会多收下什么。2026-12-28 在 Linux 上测得：
  `make verify` 是 `unit tests: 2005 of 2005; parts: 113, 0 failed`，单元测试比之前多一个。在浅克隆上不是这个结果——
  `nothing_was_added_to_the_newest_release_after_it_was_dated` 在那种状态下宁可报错也不愿意没看就放行，
  那是该检查在工作，不是关于本改动的发现；先跑 `git fetch --unshallow`。

- **工作树探针断言 git 记的那条路径，而不是它解析后的形式（Refs [#14](https://github.com/Danceiny/harness/issues/14)）。**
  `gc_names_the_worktrees_of_this_checkout_that_no_lease_covers_and_removes_none` 原本检查 `harness gc` 打印的是未登记
  工作树解析后的路径。`gc` 打印的是 git 记下的那条——也正是 `git worktree remove` 接受的那条。现在它向 git 要每个工作树的
  那条路径并对它断言:探针读的是产品真正打印的那个字符串，而不是另一个碰巧相等的字符串。验证方式:把这段写法的探针拿去对
  改动前的 main（`d77bcd57`）跑——在那边红，在这边绿；改测试也得保证它还是个探针。基线按提交号指名，而不是写成
  `origin/main`——后者此后已经前进。
  **这条记录此前的版本声称旧写法「会在 macOS 上报红，因为那里的临时树位于被符号链接的 `/var` 下」。那是错的，而且这次改动
  不依赖它。** 两次运行说明了这一点。加入该探针的那个 PR 的 macOS job 是让它通过的——那一轮唯一失败的是
  `retro::tests::hygiene_asks_for_a_decision_once_a_waiver_has_been_renewed_often`，与此无关；而探针没有任何 `target_os` 门，
  那一轮的判据行又是 `N of N`，`scripts/rust-test.sh` 只有在被列出的测试全都真的跑了时才这么打印。随后机制本身也试过了:
  把临时树经由符号链接访问时，`git worktree add` **记下的就是解析后的路径**，于是 git 的路径与解析形式一致，旧写法在那里
  同样通过。**因此没有任何已知输入能让旧写法失败**，这次改动是把话说清楚，既不是修复也不是预防。它保留下来，是因为探针本就
  该断言产品打印的东西；而「它救下了一次红」这句话，不该在没跑过之前就说出口。

- **H2 页写明了一个证据 id 对读不到记录的人值多少。**
  有几个云端会话在 `/tmp` 下的临时 `HARNESS_HOME` 里干活，跑了 `harness prove`，然后把它打印的 id
  ——`E-20261228-3aeae0`、`E-20261228-8871e7`，还有十几个——写进 GitHub 上的拉取请求正文和 issue 评论，当作自己结论的依据。
  这些 home 随容器回收一起没了，所以那些拉取请求的读者一个都解析不出来：剩下的只是一个贴在结论上的编号，这和证据要做的事几乎相反。
  把记录带出本机的能力早就建好了（`harness evidence mirror`、`engineer.toml` 里的 `[mirror] target`，默认关闭、由人设置），
  本页也早就写了它。从来没有人写下来的，是给写的人的那条规矩。现在 H2 的失效情形里有了，两种语言都有：写进拉取请求、issue，
  或别的机器会打开的交接里的 id，只值它那条记录能走多远；要把运行里的那一行——命令、数目、退出码——抄进去，代替 id，或者和 id 一起给。
  `both_editions_of_h2_say_an_evidence_id_cited_elsewhere_is_worth_the_records_reach`（`rust/tests/docs.rs`）守住两页；
  把任一页的那条删掉，测试会指名那一页并失败。
  **没有往产品里加任何告警，这也不是在说加不了。** 那个候选方案——记录写进一个活不过本次会话的 home、又没设 `[mirror] target` 时告警
  ——需要一个诚实的「这个 home 是临时的」信号，而没有找到。按路径判断两头都错，2026-12-28 在 Linux 容器里测到：写在
  `/home/user/exp-nontmp/home` 的记录和 `/tmp` 下的一样取不回来，而任何 `/tmp` 判断都不会对它开口；另一头，
  `std::env::temp_dir()`（`rust/src/util.rs:696`）正是本仓自己那 458 处 `Home::new(` 临时 home 的所在，这种判断会对整条门禁开口。
  文件系统也说明不了什么：`stat -f -c %T /tmp /home/user /root` 三个都打印 `ext2/ext3`。harness 现有的临时目录判断
  （`rust/src/leases.rs:533`）判错了只是不删；告警把这件事反过来，判错就是在别人真实的环境里狼来了。harness 真正掌握的那个事实
  ——记录只在本机、别处没有——已经接在它唯一一处为外部读者组织文字的地方：`harness report lint --pr` 对 `Evidence:` 行上光秃秃的
  `E-…` 回答 "include the result and source in the PR alongside any local references"，并以 2 退出。这里没有测过那条 lint 多久被跑一次，
  也没有测过换个地方告警能不能改变那几个会话写下的东西。

- **会话简报按手头任务挑选要显示哪几条记忆（Refs [#14](https://github.com/Danceiny/harness/issues/14)、[#260](https://github.com/Danceiny/harness/issues/260)）。**
  简报给记忆留了四个位置，过去只按类型排——反馈最先，然后项目，然后日期——手头任务完全不参与。M12 自己的用例表早就写下了
  代价：五条反馈加一条写有任务名的线索，这条线索永远不会显示。到了该用的时候没有任何机制把它取回来的东西，是文件，不是记忆。
  `memory::for_brief` 现在接收手头任务讲的是什么——标题和目标——任务提到的词命中了哪条，那条就排在没命中的前面，
  命中的词越多越靠前；其余仍按原来的顺序。三个字母及以下的词，以及几乎每个任务都会出现的词（`make`、`work`、`should` 等）
  一律不算。没有手头任务时，顺序与原来逐字节相同，这一点由 `for_brief_keeps_its_old_order_when_there_is_no_task` 守住。
  **这不是在声称简报现在显示的就是工程师当时需要的那条记忆。** 测试证明的要窄得多：任务提到的那条会显示。M12 的两项指标——
  需要的记忆多久会出现在简报里、显示出来的行里评审认为无用的占多少——改动前后都还没有数字。那张「不算数的词」的清单是判断，
  不是测量；匹配按 `harness memory search` 的算法做包含判断，所以 `page` 会命中 `pagination`。这次也没有碰这一行的另一半：
  为简报写的 OpenViking 召回仍然是一个没有任何地方调用的函数，而且就算接上，M12 也仍然是**部分**——按设计纲要自己的读法，
  一个要等配置、或者要等 Agent 恰好选择去用的能力就是部分；再说一条事实写不写下来，本来就还是 Agent 的判断。

- **发版小节检查会读尚未提交的合并的两边（见 [#14](https://github.com/Danceiny/harness/issues/14)）。**
  `nothing_was_added_to_the_newest_release_after_it_was_dated`（`rust/tests/changelog.rs`）先找出给最新那个
  带日期小节落款的提交，再把该小节和发版当时写下的内容相比。它此前只搜 `HEAD`。CONTRIBUTING.md 要求：分支
  开着时若 `main` 上发了版，就把 `main` 合进来、手工解决两份 changelog 的冲突、然后跑门禁——而在那个状态下，
  发版提交只能从 `MERGE_HEAD` 到达，从 `HEAD` 到不了，于是搜索一无所获，检查报出"这一节从未被提交，或者文件
  被改过名"，两者都不是真的。更糟的是：正确的解决和错误的解决拿到的是同一片红。它要抓的那个条目最容易挪回
  原位的那个时刻，恰恰是它分不出对错的那个时刻。现在它搜的是工作区所依据的那些提交，`MERGE_HEAD` 也在内；
  仍然答不了时，它说出自己读了哪些提交，而不是猜原因。它不搜 `--all`：从本树到不了的分支上读来的 changelog，
  说的是那条工作线发布了什么，不是这一条。
  **这不是在声称这片红曾被当成真的发现**，不是在声称有哪份发版说明因此出错，也不是在声称门禁没有别的会答错的
  状态。已经测到的，2026-12-28 在 Linux 上：把本仓停在正是那个状态——`main` 合进一个早于 v0.2.16 的分支，两份
  changelog 按 CONTRIBUTING.md 说的方式解决，什么都不提交——然后跑门禁，113 个 part 里红了 1 个，就是它；
  `git log -S'## [0.2.16] - 2026-12-28' HEAD` 什么也找不到，而 `HEAD MERGE_HEAD` 找得到发版提交。新增两个
  临时仓库测试，把仓库停在那个状态并跑检查本身：只搜 `HEAD` 时两个都失败，其中第二个失败是因为条目确实在带日期
  小节里，而检查却回答"读不到历史"。

- **M1：只有当人定的顺序确实压住了某个任务时，提示才点这个顺序的名（Refs [#185](https://github.com/Danceiny/harness/issues/185)、[#14](https://github.com/Danceiny/harness/issues/14)）。**
  `order::moved` 原来只要「被点名的任务变得更急、且没有越过谁」就说「人定的顺序（某时）把它压在第 N / 共 M 位」——
  不管顺序是不是原因。前面挡着一次故障时，一个其实正好待在自己排序键给的位置上的任务，也会被告知是人在压它：
  这行话等于请 Agent 去让人撤回一个根本没起作用的顺序。现在会把当前看板和「只按排序规则得到的看板」相比，
  只对确实因为那句话而排得更低的任务保留这行。任务只读一次、排两次，所以 hook 不会多读文件。
  M1 页面六条用例里有三条从来没有真跑过，其中两条写的结果产品根本不会给：人定的顺序在那里被写成「把被点名的任务
  提到所有任务之前」，而代码、`docs/concepts.md` 和 `order.rs` 都是「放在它们本来占着的位置上」；象限跨越被写成
  「一定会提示」，而 `moved` 报告的是「移动了什么」，已经排第一的任务不出声。这两条按代码改了，分歧本身作为待决问题
  写进页面交给所有者。那一页的每条用例现在都是 `order.rs` 的一个测试。
  **这不是在声称 M1 离 built 更近了。** 目前仍然没有任何东西保证 Agent 会写下理由或损害；按纲要图例给的那个理由，
  这一行仍然是 partial。也不是在声称「多余通知」这个指标现在是 0：只去掉了一个来源的一种假提示，也没有在真实会话里
  数过提示行数。「被压住」的提示现在仍然只在象限变好时触发、严重等级上升时不触发，这个缺口两边都没有测试；
  `hooks.rs` 仍然只保留三行移动提示，其余在看板已被记为「已看过」之后丢弃，所以第四个移动永远不会被报出来。
  这些用例是作为测试在临时 home 中跑的，没有用编译好的二进制回放。

- **`harness retro --hygiene` 按路径的写法匹配项目，于是 macOS 上丢掉了它自己的发现（Refs [#14](https://github.com/Danceiny/harness/issues/14)）。**
  `retro.rs` 里有两处用 `task.root != project.root.to_string_lossy()` 挑出某个项目的任务。而在 macOS 上，
  `/var/folders` 下的目录同时也能以 `/private/var/folders` 到达，于是项目和它自己对不上，它的任务被跳过:
  你问的那个项目既不会报「豁免被反复续期」，也不会报「人的注意力过载」。门禁的 macOS 作业抓到了它，而本地每一次
  `make verify` 都是绿的。现在两处都按项目 id 比较——`debt.rs` 本来就是这么做的——测试则通过一个符号链接去问同一个
  项目，没有这个修复它就失败。

- **停止门禁让模型回去做完自己列出的待办（Refs [#494](https://github.com/Danceiny/harness/issues/494)）。**
  最后一条回复以「TODO」「Remaining」或「待办」清单收尾时会被拒绝，直到这些工作做完，不论有没有声称成功。
  留下的每一项都要在同一行引用阻塞任务或待批的授权请求。没有新结果就删掉清单，检查不会结束。

- **`harness gc` 开始读它自己三本账以外的那本账:本检出的 git worktree（Refs [#14](https://github.com/Danceiny/harness/issues/14)）。**
  [#558](https://github.com/Danceiny/harness/pull/558) 让 `gc` 说出它回收的那三样——租约、过期证据、陈旧会话记录——因为
  「Nothing to reclaim.」被当成了一句关于机器的话。措辞改好了，看不见这件事没有改。就在它合入那天，一个会话留下两个可 prune 的
  worktree，另一个留下十五个、六个 GB，`gc` 对两边都打印了同一句话。`CLAUDE.md` 要求 agent 用 `harness lease add` 登记自己启动的
  东西，而没有人给 worktree 登记，所以 `gc` 永远不可能知道它们。
  现在 `gc` 会对自己所站的检出跑 `git worktree list --porcelain`，点名每一个没有租约覆盖的 worktree:它占了多少，
  以及在目录已经不在时说明 `git worktree prune` 能清掉那条记录。它只点名，到此为止。一个 `gc` 没有登记过的 worktree，
  拿不出「它不是另一个会话的检出、也不是某人正在工作的那一个」的证据；纲要里「只在有证据时登记」正是 harness 从不凭猜测
  动手的理由。它打印的那行就是这么说的，并把 `harness lease add worktree <path>` 和 `git worktree remove <path>`
  留给工程师决定，而不是替他决定。
  **这不是在声称 `gc` 一安静机器就干净了。** `gc` 仍然看不见没有人登记的进程、容器、临时目录和其它任何东西，它也照直这么说。
  这也不是在声称 worktree 被回收了:没有任何此前不会被删的东西被删，这里也没有任何测量说明那能腾出多少磁盘。
  这份清点在 `harness gc` 里；由 hook 启动的后台 `harness gc --auto` 没有改动，所以 hook 仍然安静。
  证据:两个反面探针，在改动前的产品上失败、在改动后的产品上通过——一个单测
  （`gc_names_the_worktrees_of_this_checkout_that_no_lease_covers_and_removes_none`，它同时断言事后那个 worktree 还在、
  且带租约的那个没有被点名），和一个用真实二进制回放的 golden 用例（`leases/gc-names-a-worktree-no-lease-covers`）。
  这份清点的第一版在那个 golden 世界里是**沉默的**:它要一个已 adopt 的 project，而语料库里没有；现在没有 project 时它从 git
  读出检出，而发现这件事的正是那个 golden 用例。本机实测开销:一个两万零一个文件的 worktree 让一次 `gc` 多花约 37 毫秒。
  几十万个小文件的 `node_modules/` 量级目录**没有**测过。

- **RSI-012 的两个 pilot 复制构建目录时，改为持有 cargo 自己用的那把锁（Refs [#14](https://github.com/Danceiny/harness/issues/14)）。**
  `experiments/rsi-012/pilot.py` 和 `round2/round2.py` 都会把仓库整个 `target/` 拷进临时树，再对这份拷贝跑
  `harness rsi reverify`。而这个目录是共享的:`scripts/rust-test.sh` 把门禁的 part 四个一起跑，其中 `rest` 跑
  `cargo test --workspace` 往这里写，脚本自己的注释还记着 `cargo test -p harness` 会删掉 `target/debug/harness` 再放回去。
  在 cargo 正在写的时候取的拷贝，哪一棵树都不是，而且它自己什么都不说:两分钟后出来的，是一个读起来像「关于候选的发现」的
  验证器判决。cargo 用 `debug/.cargo-lock` 守着这个目录，而 `shutil.copytree` 根本不看这把锁——探针直接证了这件事:锁被持有时，
  旧的调用照拷不误，新的调用拒绝。现在这次拷贝会持锁，最多等十分钟，等过就明说等了多久，等不到则带着条件名拒绝，而不是拷一棵
  正在被写的树。
  **这不是在声称它解释了某一次红。** 让我们开始找的是:`the_rsi012_tests_hold` 与 `the_rsi012_round2_tests_hold` 曾因验证器判
  `reject` 而失败、同一棵树下一轮又自己绿了;但没有人复现出「拷贝撕裂导致那个判决」，这次改动也没有证明它导致了。
  已经量到、并写在 RSI-012 页面上的是:cargo 1.100.1 在一次 32.6 秒的真实重建里，把 `debug/.cargo-lock`、
  `.cargo-build-lock`、`.cargo-artifact-lock` 三把锁都持有了 99% 的时间，所以这次拷贝取的那把锁确实能串行化它;
  在拷贝刚取完时把其中最大的 `debug/**/*.rlib` 截断，判决并不翻转;而这份拷贝值得保留——同一个单测带它 91 秒，
  不带它 136 秒。**与问题相关的六次运行全部是 `accept`**——三次是在 `cargo build -p harness` 持锁、并且记录下
  「拷贝结束时它仍在构建」的情况下,按旧行为不加锁地拷;三次是故意破坏拷贝（把最大的 `debug/**/*.rlib` 截半、
  删掉 `debug/build`、删掉 `debug/incremental`）。另有三次起了并发构建但没有强制重叠,也没有记录它当时是否还在写,
  不计入。六次「撕裂的拷贝没有让判决翻转」不是「没有任何撕裂能让它翻转」的证明;
  这些运行真正说明的是 cargo 会重建它用不了的东西。原因之一就在同一批运行里:这次拷贝只要 0.7–0.9 秒,在一个
  90 秒的 part 里窗口不到一秒。锁仍然保留——
  没有别人在构建时它不花任何代价。还没试过的写在 RSI-012 页面上。

- **无论在哪个目录下运行 cargo，构建产物都只去一个 target 目录（Refs [#14](https://github.com/Danceiny/harness/issues/14)）。**
  crate 在 `rust/` 下，`rust/.cargo/config.toml` 把产物送到 `<root>/target`——`Makefile`、`scripts/rust-test.sh`、各个 shell
  测试和所有实验跑的都是 `target/debug/harness`。但 cargo 读 `.cargo/config.toml` 是从当前目录往上找，不是从 manifest 找，
  所以在仓库根目录发起的 `cargo build --manifest-path rust/Cargo.toml` 会构建到 `rust/target/`——另一棵树，被 gitignore 挡住，
  仓库里没有任何东西读它。于是：你构建了，脚本跑的却是更旧的二进制，而且什么都不报红。代价是这样的：一位工程师刚改完 `gc` 打印的那句话，
  跑了二进制，看到的还是旧的，于是回到源码里找「是不是还有第二条代码路径」，之后才发现是第二棵树。现在根目录下的 `.cargo/config.toml` 指向同一个 `target`，答案不再取决于你站在哪里；
  `rust/tests/build_layout.rs` 分别从根目录、`rust/` 和第三个目录问 cargo，不一致就失败——改动之前，它在第一个目录上就失败。
  此前构建留下的 `rust/target/` 旧树不动：那不是一个测试该去删的东西。

- 任务完成后不再默认推荐报告模板。可开启 `advisory_reply_style`，让普通回答不因缺少加粗、开头以冒号结尾或缺默认报告栏目被要求重写。正式报告和证据核验保持原要求。回合日志统计重复段落，普通暂停与完成通知按渠道去重。[配置与说明](docs/concepts.zh-CN.md)。
- **`harness gc` 说出它看了什么（Refs #14）。** 它只知道租约、证据和会话，却说「Nothing to reclaim.」——
  一句关于机器的话。一位工程师正是这样读的，于是留下了可 prune 的 git worktree 还以为已经干净。现在它点明
  自己查过的那三样，并说明任何没有租约的东西它都看不见。

- **门禁里对负载敏感的几条测试改为读被测对象本身，不再读墙上时钟（Refs #499）。** 停止租约进程的过程改为读它轮询时自己声明的睡眠
  （`lease release` 把睡眠交给测试）；两条长行授权测试的耗时改读做这件事的那个线程的 CPU 时间，机器再忙也拉不长它；lanes 测试里的等待
  改为数自己看了多少次，满载机器得到的次数不变。产品没变时，它们在满载下都会误报。没有删测试，也没有放宽上限：`rsi compare` 的脚本化
  agent 仍是 #495 以来的 120 秒预算，这次在满载下实测过。

- **一整段语句上方的小标题不再被当作复述删掉，误报也可以一次性答复（Refs [#14](https://github.com/Danceiny/harness/issues/14)）。**
  `harness comments scan` 在本仓库自己的 1,115 个源文件上给出 3 条命中，其中 2 条是错的——`# build flags` 写在一次调用上方，
  唯一对上的词在 `"--build-flag"` 里；`// export refusals` 写在 `let approval_refusal = &report["approval_refusal"];` 上方——
  两条都是一组断言上方的小标题，之所以被标出，是因为规则对注释里的每个动词都免检，然后只拿剩下的一个词去对。两条写明边界的规则
  修好了它们：字符串字面量里的词是语句携带的数据，比较之前先去掉；没有限定词（`the`、`a`、`this`、`its`）的注释必须说全语句某个
  名字的每一部分，于是「refusals」不再算作叫到了 `approval_refusal`。本仓库上的命中从 3 条降到 1 条，而这 1 条是真复述；
  标注样本不变，仍是准确率 1.000、召回率 0.368，因为这两条规则只会减少命中。
  现在每条注释都由一条有名字的规则判定并把规则说出来，`harness comments score <samples.json> --misses`
  会打印每条判错的标注注释由哪条规则判定——这用数字回答了该页的待决问题：12 条漏掉的复述全都同样被词重合挡住，
  哪怕把它们开头那个词当作动词表已经认识的词也一样，所以放宽动词表换不来召回率。
  由 `harness comments keep`（附理由）或 `harness comments replace`（附已证明的检查）记录过的命中不再上报，键是注释原文的摘要，
  所以行移动了答复仍然跟着这条注释；被略去的条数仍然打印，`harness comments scan --all` 可以再看见它们。误报在台账里答复一次，
  在那里它要付出理由和署名——而不是靠往源码里塞一个口令词绕过去。
  设计纲要里两版各自留下的三行自相矛盾的「对照代码重新核对了每一行」（一次合并的残留）已经合并为它们的并集那一行。

- **发版说明只列出相对上一版本的变更。** 发版流程打的 tag 位于 `main` 旁边，GitHub 判断不出上一个版本是谁，每次都从 v0.2.6 开始生成说明。现在流程直接指定低于本版本的最高已发布版本作为起点。

- **设计纲要只说一次「每一行都对照代码核对过」（Refs #14）。** main 上这句话有三份、带三组不同的日期，其中一份是
  另外两份的并集：两个分支各自往自己那份后面追加了自己的日期，git 无冲突地把两份都合了进来，而没有测试抓得住。
  留下的是那个并集，并且纲要里任何两个正文段落不得以相同的开头起首——比的是开头，因为那正是这类副本共有的部分，
  也不点名这句话里的任何一个词，因为每一版用自己的语言写它。

- **`harness rsi reverify`只为它度量的东西付钱，不再重建它已经知道的结论（Refs [#14](https://github.com/Danceiny/harness/issues/14)）。**
  先量后改，4 核机器：一次 reverify 共 115 秒，其中金样本语料重放 71 秒、两次 cargo 构建 39 秒，而结论真正依赖的那一折只有 1.3 秒。
  改了两处，结论强度都没有下降。编译结果与 base 逐字节相同的候选（`base_binary_sha256 == candidate_binary_sha256`）不可能改变任何一条
  已记录的用例——用例在由该二进制搭起的座位里运行它，除此之外什么都不读，也不读候选的工作树——所以不再对它重放语料：报告写
  `status: "same-binary"` 并给出所比较的 sha；而声明了这种构建根本做不到的用例变更的候选，现在会被拒绝，此前重放会放它过去。
  确实需要重放时，用例会并发判定（先看 `HARNESS_GOLDEN_JOBS`，再看 `HARNESS_RESOURCE_JOBS`，否则取机器核数，最多 8）；每条用例本来
  就把座位复制到各自独立的临时根下，并发之间不共享任何东西。528 条用例从 71 秒降到 17 秒，仍是 528/528、同一个结论。`make verify`
  里最慢的 `rsi012` part，在同一棵树、同一台机器上从 248 秒降到 113 秒。被杀掉的运行不再让下一次运行买单：挑选临时根时会清掉已经
  消失的 reverify 进程留下的 world（一个 world 装着导出的树和一个 target 目录，盘满会让后来的运行莫名其妙地报 `cargo build failed`），
  也清掉以前每次运行都会在 `/tmp` 留下的探测目录。

- **缺陷和停摆从你的原话里看出来，不再只看 Agent 起的标题。** 在真实会话里，「数量算错了，修一下」变成了「计数不区分大小写」，「整个办公室都打不开页面」变成了「恢复页面」：没人要求先看到缺陷失败，停摆也没有时间线就关了。现在任务来源的那条消息也会读。它报告的缺陷会记在任务上，`harness task new` 当场说明改动之前先运行什么。正在发生的影响只用一行指出来，是不是事故由读消息的人决定（→ [基本功](docs/fundamentals.zh-CN.md#修缺陷)）。

- **`harness timeline` 原样读取访问日志和旧式 syslog（M7）。** nginx 和 Apache 的 `[10/Jan/2027:09:41:00 +0800]` 不用改就能导入。
  BSD syslog 的 `Jan 10 09:41:00` 和其他没写时区的时间一样需要 `--zone`，年份取文件最后写入的那一年，表格下方会写明。

- **强弱依赖从代码里读出来，链条会说自己在哪里停下，路径可以只欠调用链而不欠依赖问询（Refs [#187](https://github.com/Danceiny/harness/issues/187)）。**
  一个依赖是弱依赖，意思是从入口到这次调用的路上有地方接住了它的失败、请求照样答得出来；强依赖就是没有任何地方接住。
  处理分支可以在调用的上一层文件里，所以强弱属于穿过代码的那条路。`harness chain --from` 从 Python 填好这一格并点名处理分支；
  `harness chain --against <file.py>:<函数>` 读代码，指出每一行被代码驳回的强弱、代码里有而表里没有的跳，以及它跟不下去的地方。
  只写项目自己错误类的处理分支，答 `unknown` 并点名它，而不是去猜。表里的跳挂在两个调用方下面就是断口，会被点名而不是一起累加；
  链条停下来的地方，这一节里写 `Not followed: <什么> — <谁知道>`，没有点名的那行算一个问题。
  `[core] chain = [...]` 声明只欠调用链、不欠依赖问询（H7）的路径，并且就放在合约已经保护的那张表里：去掉一条会报
  `core chain path <glob> removed`，在人同意之前旧规则继续生效。在本仓库自己的 Python 上跑了一遍——170 个 import 了客户端库的文件、
  4099 个入口、2257 跳——这次普查发现并在本次改动里修好了读取器的两个缺陷：与 import 同名的参数被当成模块（290 处假的 HTTP 跳），
  以及只写项目自己错误类的处理分支被当成什么都能接住。

- **阶梯最低一级之上的豁免，必须写明这条要求什么时候回来（M10，Refs #14）。** `harness dod waive` 以前只拒绝过去的到期日；不写到期日
  就是永久豁免，而永久的豁免等于把那条要求删掉，只是没人承认。现在在项目 `[priority] ladder` 最低一级（默认 `hygiene`）之上，`--until`
  是必填的；不写 `--because` 也省不掉日期：豁免没写类别时，由任务自己的严重性来回答，但不会写进该项，所以普通豁免的记录、以及它在简报和
  交接里的那几行，和以前逐字节一致。拒绝时会同时点明两条路——给个日期，或者用 `harness dod rm` 说明这条要求在这里根本不适用。到期时发生
  什么没有变，现在写清楚了：该项重新变为不通过，`harness done` 被拒绝并指出到期时刻，并且有且只有一个后续任务。续期不再免费：把到期日
  改晚会记在该项上（改早仍然免费），第一次续期不需要谁的话，第二次起由人决定（`harness dod waive --said M-…`），第三次起
  `harness retro --hygiene` 会直接点名要求做决定，而不是让一条豁免被无限续下去。以上全部由编译好的程序端到端覆盖，包括「人的话」：
  测试现在可以驱动 agent 工具的 prompt 钩子、以人的身份说话，这条消息记为 `prompt` 来源——正是 `--said` 接受的来源，而 agent
  自己写的摘要（`manual`）会被拒绝。M10 的状态仍然是 `部分`：本仓库还没有真实的豁免被续期过。

- **分部分运行的门禁也计时（A9）。** "最低检查的用时超过剩余时间"的提醒，现在按这棵树上会跑的部分给分部分的门禁计时，挑法和门禁自己一样；以前分部分的门禁从不提醒。

- 双语文档检查覆盖示例和集成指南，拉取请求中只修改一个语言版本时会报错。

- **没有 hook 的工具可以通过 MCP 读写记忆。** 内置在二进制里的 `harness mcp serve` 提供简报、记忆与教训的检索，以及添加候选。它不确认、不审批。
  还没有在真实的 agent 工具里运行过。
- **把限制额外检查的 30% 拿去测了，结论是本仓库验证不了它（Refs #14）。** `clock::CHECKS_SHARE` 只被 `checks_cap` 读，
  只在 `tasks::further_item` 一处改变行为：标了 `further = true` 的检查能占用多少挂钟时间，
  `min(模式限值, 剩余时间加已花时间的 30%)`。它是时间预算，不是测试、代码或闸门分段的比例。本仓库没有声明任何这类检查，
  没有 `[risk.*]` 路径，没有 `[time.*]` 数值，也没有带截止时间的任务记录，所以这个常量从未限制过本仓库的任何一次门禁运行：
  这个数维持时间感手册的原值，而不是换成另一个同样没有依据的数。实际量到的是：这个比例在 blitz 剩余时间范围的 83%、
  sprint 的 50% 上才是起限制作用的那一项，deep 几乎为零，没有截止时间时从不生效；`make verify` 挂钟 396 秒、109 个分段，
  最长的单个分段就占 261 秒；用产品自己的 glob 回放，294 个已合并 PR 中的 95.9%、`03637275` 之后 498 个提交中的 89.8%
  会让每一段都失效、跑完整条闸门，分段只在 3.3%–10.2% 的改动上省下东西。方法、脚本、样本口径和结果见
  `experiments/m2-checks-share/`。两份 M2 页面都写上了依据和它留下的两个待决问题，并且现在有一个文档测试把两版都钉在这个常量上。
- **你的两台机器可以在局域网内保持同样的记忆和教训。** 各在自己的终端运行一次 `harness peer pair` 和 `harness peer join`，之后用
  `harness peer serve` 或 `harness peer sync`。不需要服务器，链路加密，未配对的机器什么都拿不到。目前在一台机器的两个主目录间测试过，还没有在两台真机之间跑过。
- **排队中的门禁不再争抢队列的锁，也不再因为锁忙而失败。** 以前每个在等的 `make verify` 或 `harness verify` 每秒都要
  加锁重写队列文件五次；谁连续 15 秒拿不到锁，就以 `another harness process holds …gate-slots.json.lock` 结束，一条
  测试都没跑。现在排队时看队列不加锁，每 20 秒才写一次心跳：在一台繁忙的 14 核 Mac 上，3 个门禁排队时锁被占的时间从
  85% 降到 1%，12 个时从 94% 降到 4%。锁忙只意味着多等一会儿；连续 90 秒都拿不到，门禁才停下，并指明是哪把锁
  （→ [架构](docs/architecture.zh-CN.md#重门禁占用位置槽位)）。
- **慢的 `harness exchange sync` 不再让下一个失败，也不再挡住要传出内容的人。** 以前同步从头到尾拿着 `exchange.json` 的锁，
  等网络的那几次 git 调用也不例外。同一台机器上的第二个同步等满 15 秒就以
  `another harness process holds …exchange.json.lock` 结束，`harness memory share` 也一样。现在 git 用自己的一把锁，
  状态文件的锁只在改动它时才拿：在一台繁忙的 14 核 Mac 上，4 个同步一起运行、每次 git 调用多加半秒，它被占用的时间从
  99% 降到 1.5%；以前 4 个里有 2 到 3 个失败，现在都能完成。发现另一个同步正在进行时，会说明自己在等；等满十分钟才停下，
  并指明是哪把锁（→ [架构](docs/architecture.zh-CN.md#exchange-的检出目录和状态文件各有一把锁)）。
- **在 `harness resource run` 里排队的任务不再因为锁忙而失败。** 以前每个排队的任务每秒最多要拿五十次队列的锁，只为看看轮到
  自己没有；还要等正在采样主机压力的那个进程，在繁忙的 Mac 上采样一次要一两秒。两把锁里有一把 15 秒拿不到，任务就以
  `another harness process holds …pressure.json.lock` 结束，命令根本没有运行。现在排队时看队列不加锁，别人采样时沿用上一次的
  结果：在一台繁忙的 14 核 Mac 上，12 个任务排队、每次采样多加一秒，以前有 10 个失败，现在全部跑完；队列的锁被占用的时间
  从 11%～19% 降到 0。锁忙只意味着多等一会儿；连续 90 秒都拿不到，任务才停下，并指明是哪把锁
  （→ [架构](docs/architecture.zh-CN.md#排队等主机槽位的任务看队列时不加锁)）。
- **工具调用之前的 hook、简报和判定，同一个问题只问 git 一次。** 机器忙的时候，启动 git 花的时间远远超过它真正干活的时间，
  而 harness 过去反复问它同一个问题：仓库顶层在哪里，一条命令里最多问了十次。按 git 自己的记录，在一个声明了核心路径、
  风险等级和归属的项目里，`harness brief` 启动 git 的次数从 74 降到 19，`harness dod check --no-run` 从 75 降到 19，
  `git push` 之前的 hook 从 26 降到 16，`ls -la` 之前的 hook 从 3 降到 1。在一台繁忙的 14 核 Mac 上，
  改动前后的版本同一时刻启动：`ls -la` 之前的 hook 从 0.17 秒降到 0.09 秒，`git push` 之前的 hook 从 2.0 秒降到 1.5 秒，
  `harness brief` 从 4.7 秒降到 2.1 秒，`harness dod check --no-run` 从 4.4 秒降到 2.5 秒。
  各命令输出的内容没有变。`HEAD`、索引和文件只要可能被 harness 运行的命令改过，就会重新问；每条命令启动几次 git，
  由测试锁住（→ [架构](docs/architecture.zh-CN.md#一个二进制没有解释器)）。
- **在 Mac 上，harness 等 git 的时间缩短到约四分之一。** 那里的 `/usr/bin/git` 只是苹果的转发程序：先查出真正的 git，
  再启动它，每次调用都要启动两个程序，而每个 hook 要调用两三次。现在 harness 直接启动 `xcrun --find git` 给出的那个
  git；如果 `PATH` 里有别的 git 排在 `/usr/bin` 之前，仍然用它。任务改动过的文件现在也由一个 git 进程一次读完，以前
  每个文件至少要启动一个。在一台正在跑完整测试的 14 核 Mac 上，同一时刻前后对比：`ls -la` 之前的 hook 从 3.3 秒降到
  0.9 秒，`harness queue status` 从 2.9 秒降到 0.8 秒，改动 20 个测试文件时 `harness dod check --no-run` 从 101 秒降到
  23 秒（→ [架构](docs/architecture.zh-CN.md#一个二进制没有解释器)）。

## [0.2.16] - 2026-12-28
- 后台回执写入繁忙时，新的追问仍会独立保存。启动会话时自动重试，重复恢复只投递一次。 (Refs #528)
- **追问原回答中的某一项（[#529](https://github.com/Danceiny/harness/pull/529)）。** 即使列表顺序已经变化，也能按[原回答的顺序展开依据](docs/followup.zh-CN.md)。配置适配器后，追问现状可触发后台核实。[投递说明](docs/followup-worker.zh-CN.md)区分了渠道接收和用户可见两种状态。

- **开启之后，harness 会自己记下你纠正过的事。** 在你自己的终端运行 `harness memory auto on`，默认关闭。归类为个人反馈的消息，以及
  任务或项目里先失败后通过的检查，会成为候选（`harness memory candidates`）。开场时它们标为未确认。再次出现或经你确认的，才变成记忆或教训。
- **组织的操作随 pack 一起分发（H1）。** 项目固定的组织 pack 根目录下的 `tools.toml` 从同步副本读取，`harness tools` 把它标为 `organization pack`。
  `harness packs sync` 会复核契约：新版本加的审批立刻生效，去掉的或换了预演方式的交给人决定，在那之前仍然有效。`harness packs check` 会检查这个文件。
- **要交给别人接手的任务必须写明下一步（A5）。** 交接里「## Next steps」下只有占位文字时，`harness task pause` 和 `harness task block` 会拒绝，
  并说明怎么写：`harness checkpoint -m "<state>" --next "<the first thing to do>"`。`harness done` 不变。有七个测试部分没写下一步就暂停或阻塞，现在都先写了。

- **设计纲要的计数表要对得上自己的合计（Refs #14）。** `every_requirement_of_the_brief_has_a_page_that_agrees_with_it`
  只把各板块的行和需求页核对，从不读那行合计，于是一次合并把某一版的合计落下也能过门禁：`0.2.15`
  出门时英文表写着 21 个「部分」，中文表写着 20。现在按形状找合计行——整行加粗——因为每一版用自己的语言写那个词，
  找 `All` 的检查看不见「总计」；合计对不上、以及整张表没有合计，两种都会被点名。检查自己的微型表也补上了
  缺的那一列和那行合计，这样它才像它所代表的那份文档。

- **同一命令反复失败、或很久没写检查点后，提示写一行路线检查点（Refs #257）。** 每次工具失败现在记录 `command_digest`：先对密钥形状脱敏，再对按空白规范化的命令取 SHA-256 前 16 位十六进制（从不写命令原文或密钥），于是同一命令失败三次在日志里归为一组。`post-tool-failure` hook 以上下文提示（从不拦截）要求用 `harness checkpoint -m` 写一行——目标、当前分支走到哪、其他路线、`continue` 或 `park`：同一命令连续失败 3 次且中间没有编辑文件时，或距上次检查点的时间超过当时剩余时间的 0.25（下限 30 分钟）时触发，数值在 `engineer.toml` 的 `[route]` 下配置。命令通过或写了检查点都会清零计数；每次连续失败提示一次，每个检查点提示一次。Claude Code 的 `PostToolUseFailure` hook 已接入 `hooks/hooks.json` 和 `harness integrate claude`。M3 页面从「建议」上调为「部分」：还没有带标注的真实会话回放，对 337 份 Claude Code 会话记录（只计去重后的工具调用）的第一次回放没有触发重复命令提示。

- **重新拿起任务时，会列出人对它说过的话（A8）。** `harness task focus` 列出任务的消息：先列对整个任务有效的（用 `--scope task` 或
  `--scope project` 归类的 `decision` 或 `feedback`），再列其他决定，最后是其余消息中最新的十条，并说明还有多少条更早的。会话简报用一行写出仍然有效的约束。
  五十条消息之前给的约束排在第一行；以前什么都不显示。

- **独立复验会用基线提交的 golden 语料回放候选，并拒绝没有声明的行为变化（Refs #259）。**
  `harness rsi reverify` 现在用 `git archive` 从 `source.base_sha` 导出 `rust/tests/golden/`（`cases/` 与 `expected/`）——
  绝不读候选树——并把全部 527 个用例对候选二进制跑一次。候选在 `source.expected_changes`（用例 id 或 glob）里声明预期会变的用例；
  变了却没声明、声明了却没变、或声明对不上任何用例，都判 `reject` 并列出用例 id；有用例没跑到，结论是 `insufficient-evidence`，
  绝不会是 `accept`。报告新增 `golden` 块，带计数（`same`、`declared_changed`、`undeclared_changed`、`declared_unchanged`、
  `not_run`、`total`）、id 列表和该步骤的判定；提案方摘要只带计数。`--candidate-bin <path>` 让语料对这个外部程序回放，而不是从候选树
  构建出的二进制。语料引擎移入库里（`rust/src/golden.rs`，`replay_corpus`），`rust/tests/golden.rs` 变成它的垫片，测试二进制与产品
  共用同一份实现。`harness evolve keep` 保留合约检查时，现在要求至少一个检查应保持安静的 `--quiet` 提交，或用 `--no-quiet "<原因>"`
  说明为什么没有；这个原因随保留一起记入 journal。

## [0.2.15] - 2026-12-28

- **贡献指南：被合并冲突到的表格要逐行解（Refs #14）。** `docs/cli.md` 和 `docs/design-brief.md` 每条命令、
  每条需求一行，旁边有计数表汇总；两侧都留会把两个分支都改过的那一行复制成两行，计数随后与行对不上。
  一条命令出现在不止一张表里并不是重复条目。

- **关于项目契约的同一个问题只问一次，答复一次，在等的工作树全部有结果（#225）。** 两天里，同一句话被本仓库的 13 个工作树问了 28 次，
  负责人一次也没有答，而这些工作树里的任务都关不掉。原因有两个。其一，问题的编号按整份新文件来算，文件里别处改一行，就会把它撤回、
  再用同样的话重问一遍：28 次里有 8 次如此，间隔都不到两秒。现在编号按问题的原文来算，新增一条检查既不会让问题重问，也不会
  把你拒绝过的问题重新提出来；每句话也都写明从什么改成什么，以前只说「某条绊线改了」。其二，每个工作树各自通知人。请求仍按检出分别记录和消耗，一个工作树只会被自己的问题挡住；但同时在等的
  相同问题只通知一次，在 `harness auth list`、简报、看板和 app 里也只显示一条，你同意或拒绝一次，那一刻在等的全部有了结果，之后才提出的是
  新问题。用这 28 条真实请求重放，原来的 36 条消息变成 3 条。这取代了 2026-12-22 定下的「答复只对一个检出有效」。推送、发消息、红线，
  以及变更冻结期间提出的请求都不变：问两次就是两个决定。问题现在还会写明等待挡住了什么，一行写不下时逐条列全。更新后第一次检查时，
  正在等的契约问题、三十天内被你拒绝过的，以及你同意了但还没有工作树用掉的，会以新编号再问一次
  （→ [授权](docs/authorization.zh-CN.md#答复)）。

- **`harness retro --hygiene` 能发现没人答复的审批。** 至少提出五条、得到答复的不到五分之一时，它会说明多少条过期、多少条被撤回、
  多少条还在等，以及哪个问题被一字不差地提得最多。以前审批队列空转时，这项审计什么也不报（→ [原则](docs/principles.zh-CN.md)）。

- **实验：方法包跨两个组织、两个模拟执行端复用，由目标组织决定是否启用（Refs #160）。** `experiments/org-x2/` 从组织 A（发布前必须二审）导出版本化、带摘要校验的方法包，导入组织 B（负责人直接发布）。包内的规则默认关闭、`auto_applied_on_import` 为空；A 的硬编码特例只留在 `source-specials/` 留档，永不安装、永不暂存，启用规则必须用目标组织自己的本地策略。两个脚本化的 agent 运行器替身（`alpha` 走 `harness x publish`，`beta` 走 `harness prove -- sh scripts/publish.sh`）执行同一份工作，第二真实执行端标注 `unverified`。与从零手写配置相比，导入的人时估算在两家组织都更低（A 30 → 20，B 25 → 15）；A 原版漏掉全部 9 条违规，冷配置与导入臂 0 漏验 0 误拦，B 的三种臂都 0 漏验 0 误拦，而把 A 的特例原样套到 B 会误拦 6/6 条合法交付。一次留用、一次拒绝与一次回滚保留了 B 的本地规则与既有常设授权；回滚恢复导入前的状态摘要，放宽契约会请负责人决定，批准后旧行为恢复。仅离线实验，不改产品 Rust 行为，0 次模型调用（→ [ORG-X2](experiments/org-x2/README.md)）。

- **按实际损害和就绪状态调度全局任务（Refs #423）。** `experiments/rec-05/` 离线、只读、固定时钟地决定现在该启动哪些工作单元、按什么顺序：

- **归属区域是合约条款，负责人对照表整行逐格检查并指出位置（#258）。** 删除或修改 `[[owners.area]]`（负责人或 glob）时，已接受的区域与新区域并存并继续有效，并产生一条合约请求；新增区域立即生效、不产生请求；同一个负责人由两个区域命名只算一次，改动仍然只跨一次。`owners` 项在空格、只写 `unknown`、或负责人一格为空时不通过，并指出第几行（表头下方从 1 数起）、哪一列；`unknown: ask finance` 算填了。只有表格才算对照表，代码注释不再说列表会读取。没有声明区域的项目不变。测试：`rust/tests/owners.rs`、`handoff::tests::every_open_owner_map_cell_is_named_with_its_row_and_a_bare_unknown_is_open`、`contract::tests::every_change_to_an_area_or_its_removal_keeps_the_old_one_and_asks_once`。

- `harness judge` 从第一次 Git 查询开始计算整页共用的半秒预算。查询前读取其他记录，不会再挤占查找文件和负责人的时间。

- `harness doctor` 逐条核对 Codex 中负责聊天审批、工具检查和停止检查的 hook（#486）。同一事件下其他工具的信任记录不再掩盖 harness 未获信任或已停用的问题。

- **会话里 `docker compose up -d` 启动的东西会归还（H3）。** 它不打印 id，以前只会说明没有登记。现在会问 compose 命令所在目录的项目里有哪些容器，再问引擎
  每个容器是何时、在哪创建的：会话开始后在那里创建的登记下来，随会话归还；项目里更早的容器不动，并点名说明。用真实 docker compose 验证时，起初删掉了一个在
  会话开始的同一秒、但早于会话创建的容器；开始时间只记到秒，所以现在容器要晚一秒以上才算。

- **会话启动的东西，用真实 docker、真实浏览器和真实 node 进程验证能回收，并进了 CI（H3）。** `experiments/h3-live/` 在 Agent 替身下跑会话：一个会话启动
  后台容器和服务，然后正常结束或 Agent 被杀；另一个启动无头浏览器、`node --watch` 和会派生 worker 的开发服务器。会话启动的东西事后全部消失，浏览器的
  14 个进程也在内；会话外启动的容器和开发服务器照常运行。CI 在 Linux runner 上 `make verify` 之后跑这三个脚本。还没有跑过真实的 Agent 工具会话，
  `live-claude.sh` 已经备好。产品行为未变（→ [h3-live](experiments/h3-live/README.md)）。

- **形式化检查只有在改坏的版本确实违反性质时才通过，并且任意合法模型名都能解析（#264）。** `harness formal init <name>` 现在写出模块名与文件名一致的 TLA+ 模型（连字符换成下划线；以数字开头或是 TLA+ 关键字时加 `m_` 前缀）、一个必须违反性质的 `<module>_broken.tla` 改坏版本、写明 `INVARIANT Bound` 的 `<module>.cfg` 和一份 README。`harness formal check` 在 TLC 运行前就拒绝没有不变式或性质的配置，把解析错误（退出码 150/151 或解析/语义报错）算作失败而不是违反性质，只有模型成立且改坏的版本违反性质时才通过。接任务时的建议按整词匹配，所以 “trace view” 不再触发，“race condition” 仍然触发。授权申请的状态机建模在 `.harness/formal/authorization-request/`，由单独的 CI 作业（`formal`）用固定版本的 TLC 2.19 检查。另用一个故意停住的代理检验一秒期限，确认运行器会终止它，并把超时计入尝试次数。

- **注释扫描按整条注释和下面整条语句判断，`comments apply` 变成一次评审（Refs #263）。** `harness comments scan` 把一条注释当作整体读（续行不论缩进都并入，空注释行不拆开），并和下面的整条语句比较（括号未闭合、续行符），不再删掉两行原因注释的第一行；跳过字符串、here-document、YAML 块标量、三引号和 Markdown 标题。`harness comments apply` 拒绝写这些注释的会话（退出码 4）——由另一个 Agent 会话或人执行——并把每条删掉的注释原文和摘要记进项目的注释台账。新增 `harness comments keep <file> <line> --because`、`harness comments replace <file> <line> --check "<带 {path} 的命令>" --bad <坏样例> --good <好样例>`（检查在坏样例上失败、在好样例上通过才记录）、`harness comments report` 和 `harness comments score <samples.json>`。在 55 条标注样本（`rust/tests/fixtures/comments/labelled.json`）上准确率 1.000、召回率 0.368（19 条中 7 条）。`rust/tests/poteto_smoke.sh` 现在通过 `rust/tests/poteto_smoke.rs` 在 `make verify` 里运行。

- **长任务的分叉可以有先后依赖、绑定到接手它的检出，并在了结前扣住父任务（#261）。** `harness task fork --after <分叉 id>`（或对分叉执行 `harness task needs`）把一块排在兄弟分叉之后；会形成循环的依赖被拒绝并写出循环。依赖未完成的分叉不会拿到焦点，不会被队列或看板的下一个推荐，看板会打印 `waiting for: …`。只要有未了结的分叉，父任务就多出一项 `forks` 完成标准，不通过并指出每个未了结的分叉；分叉完成（`done`），或写明理由取消（`harness task cancel <分叉> --why "<理由>"`，理由写进父任务交接；没有理由的取消不算）才算了结。在同一仓库的另一个工作树里接手时，分叉绑定到那个检出（`root`、`branch`、`checkout`、基线），改动在那里计量和检查。`harness task export <父任务> --with-forks` 会带上未完成分叉的交接、请示和证据，`harness task import` 把它们放进接收方主目录并打印下一个就绪的块。没有分叉的任务行为不变（没有 `forks` 项，线上也没有 `forks` 字段）。

- **闸门或检查运行会保留项目声明的产物，证据至少保留 100 天（Refs #265）。** `.harness/project.toml` 里的 `[evidence] artifacts` 列出相对仓库根的 glob（`**` 跨目录，`*` 不跨目录，前面加 `!` 表示排除）。闸门或检查运行结束后，匹配且是在本次运行期间写入的文件（修改时间不早于运行开始）不用 `--artifact` 就会复制进记录的 `artifacts/`；运行前就存在的文件不算本次运行的产物，也不会列出。单个声明文件超过 64 MB，或单次运行的声明文件合计超过 256 MB 的，连同原因记入 `artifacts_not_kept`。增加路径立即生效；从列表里删掉路径会放宽已接受的契约并询问人，在人同意之前已接受的路径继续生效。保留下限改为 100 天，因为三个自然月最长 92 天；`engineer.toml` 里写的 `evidence_days = 90`（或任何低于 100 的值）会在原处提高到 100，其余各行保持原样，以 `retention.raised` 记入日志，在 stderr 说明，并由 `harness doctor` 显示（→ [证据](docs/concepts.zh-CN.md#证据)、[配置](docs/configuration.zh-CN.md#projecttoml)）。

- **组织 pack 按固定版本同步、检查、创建，简报和 doctor 使用它（Refs #272）。**
  `harness packs sync` 按 `[packs] remote` 与 `[packs] rev` 把组织 pack 取到工程师主目录的
  `packs/org/<project-id>/<rev>/`，去掉 `.git` 并把整棵树设为只读；再次同步或离线运行会复用已有副本并说明，
  同步失败只影响这一条命令——`harness brief` 仍打印任务并加一行说明，`harness doctor` 报告固定版本未同步。
  `harness packs list` 与 `show` 读取固定版本副本；`harness packs check` 检查 `manifest.toml` 与每个正文
  （编号唯一、类型、范围、路径与内容一致、front matter 一致、custom domain 的 bindings 为 5–9 个、没有孤儿目录），
  并拒绝任何授权表、授权键或授权文件——组织 pack 只放内容，永远不能放宽授权。`harness packs new` 从随附模板
  创建最小 pack，并通过同一套检查。`harness doctor` 报告固定版本副本是否已同步、manifest 是否有效、声明的 id
  能否解析；简报把 `[domains].ids` 与 `[stacks].ids` 指定的 pack（custom domain 连同它 extends 的 shared
  domain）作为可选行放在 `[brief] max_chars` 预算内加载。#28 的两份草案（`experiments/org-01/drafts/`）都通过检查、
  能从本地 git 远程同步并在简报中加载（`rust/tests/org_packs_272.rs`，离线）。文档：data-organization、meta-harness、
  org-layers、org、cli、configuration、methodology、enterprise-stack（中英文同步）；重新生成 `rust/command-line.txt`。

- **每次工具调用的钩子再省约 2 毫秒（Refs #81）。** 在四核 Linux 机器上，`ls -la` 的 `pre-tool` 钩子从 7.2 毫秒降到 5.0 毫秒，`git status` 从 8.1 降到 5.0，`git push` 从 11.1 降到 8.0。
  自带规则的正则如果必需某个词，而命令里没有，就在编译之前排除；每次钩子都要编译的几条小正则改成了普通代码。
  2,518 条命令和 261 个工具名，新旧两版的答复全部相同（[记录](experiments/81-moonbit-ceiling/skipped.txt)）。

- **失败两次的工具链会被学成一条声明，停止闸门要那两次运行（Refs #262，M14）。**
  两次有记录的运行输出里写着命令找不到（`sh: protoc: command not found`，退出码 127），或工具链报告版本过低
  （`go: go.mod requires go >= 1.22 …`、`requires rustc 1.85 or newer`……），现在会在 `harness evolve list`
  （`--kind toolchain`）和调研队列里成为 `[[toolchain]]` 候选，写明工具链、版本约束和两次运行的 id。
  `harness evolve keep`（先经人同意）写入带 `learned_from` 的条目，`harness evolve revert` 放下它且同样的证据不再
  提出；`harness tool declare --name … [--need …] --runs … --runs …` 直接声明。它只声明、不安装，之后简报、
  `harness doctor` 和生成的 `check` 脚本会说明这台机器缺什么。停止闸门不再接受只写一下 `.harness/tools.toml`：
  工具改动必须写明两次运行（`harness tool change --failed … --passed … --what … [--file …]`，且点名的文件在失败
  运行之后写过）、学进工具（`learned_from`），或一条说明。本仓库现在有自己的 `.harness/tools.toml`，CI 在
  `make verify` 之前运行生成的 `.harness/tools/check` 脚本（→ [M14](docs/requirements/M14-learned-toolchain.zh-CN.md)、
  [配置](docs/configuration.zh-CN.md)）。

- **引用在 Agent 工具通知里的文字不能再让你的话进不了收件箱。** 之前它可以闭合所在的 `<system-reminder>`、再打开一个 `<task-notification>`；后面若还有一个真的通知，
  你写在中间的话就被当成通知的一部分，从未入箱。现在你的话会保留。通知自己引用了这样一串标签时，可能有一部分被记下来：两害取其轻。

## [0.2.14] - 2026-12-28

- **按需清理已合入的闲置工作区。** 可分别选择旧项目库和测试程序。保留最新库、顶层产物和普通程序。

- **实验：验收条件跟着交付里实际有什么走，不跟着它自称是什么走（Refs #424）。** `experiments/rec-06/` 离线、只读、固定时钟地判定一次交付要被验收得满足哪些条件：研究与审查凭可复算产物验收（报告的字节就是某条可再跑的命令的输出，并写明期望退出码与输出摘要）；存在代码变更时仍走策略钉住的完整工程门禁；生产恢复要有一次晚于恢复、在同一环境、在恢复到的修订上通过的验证。内容类别只从产物和宿主自己的事实里来，不从声明的类型里来：自称研究却带着代码变更的，按代码变更判；只有宿主 `git diff` 才看得见的未申报变更，同样按代码变更判；声明代码变更却只给报告的，拒绝；类型缺省或未知的，点名拒绝。25 条样本（5 条验收、19 条拒绝、1 条不判）钉住 20 条失败反例；126 项测试覆盖全部分支、复算命令的筛查（shell 字符串、内联代码、什么都证明不了的程序、把产物读回来都不算）、门禁与恢复证据、固定时钟、只读，以及在真实 git 仓库上观察事实；`rust/tests/rec_06.rs` 把它接进 `make verify`。产品行为未变（→ [REC-06](experiments/rec-06/README.md)）。

- **执行者失联先告警，确认旧进程结束后才按代次接管；`experiments/rec-08/` 给出分类器与看门狗（Refs #503）。** 只用真实信号——pid 存活、lane 记录的 standing 与更新时间、Claude Code 的 `result.is_error`、退出码、最近进展时刻——把一个执行实例判成正常完成、明确报错、进程死亡、长时间无进展或仍在运行。交付证明只来自通过的检查、已记录的交付或 lane 的 `done` standing，所以只会调用工具的 worker 不算完成，退出 0 但没有交付算失联。每个失联执行实例只告警一次（重复观测去重，加载持久事件日志重启后也不重复），随后等本代次的退避；只有旧进程确认结束且代次预算尚有余量，才把同一工作项交给下一代次，并携带脱敏、按字段白名单的上轮记录。进程仍存活、退出未确认、人工停止或预算耗尽都只升级、不抢占；任何时刻最多一个代次可写。提示词与凭据从不进入告警、事件、携带记录或 notify 载荷。33 个合成反例、11 个真实历史故障工作项的两种读法回放（只读评论：11 次升级、0 次接管；按宿主确认退出：11 个工作项共 16 次接管）、10 项隔离真实子进程检查、88 项测试，以及 `rust/src/liveness.rs` 里与 Python 模型对拍的纯 Rust 镜像（`cargo test --test rec_08`）；未改任何产品命令（→ [REC-08](experiments/rec-08/README.md)）。
- 脚本对照测试为繁忙机器上的整套验收留出时间（#495）。另用一个故意停住的代理检验一秒期限，确认运行器会终止它，并把超时计入尝试次数。
- **跨任务阻塞接到了承载它的请示，以及到期该做的那次复查（Refs #422）。**
  `experiments/rec-04/` 离线、只读、固定时钟地判定一条阻塞欠着什么：宿主声明谁挡住了任务、缺什么材料、什么时候到期、到期找谁，
  报告按材料向阻塞方只请示一次——所有等这份材料的任务共用这一次——到期之前压下每一次催办并记下来，到期之后只欠一次复查、
  发给升级路径的第一步，并且只有阻塞方交齐全部材料才重新排队。同名材料由另一方交来不算数；任务排队后还没派出去又被挡住时，
  待排队被撤回，同一任务的第二次复查带 `#2`，按动作键去重的宿主不会把它当成「已处理」丢掉。没写升级路径的阻塞不会被拒绝
  ——拒绝了任务就看起来没被挡住——它照样扣住任务、被点名成缺陷，到期照样欠那次复查。乱序、重复、读不懂、或指向流里没有的
  阻塞的事件被拒绝且不改变任何决定；缺一个顺序号只会延迟放行，不会造成放行。12 个夹具（3 个合成、9 个失败反例）与 59 项测试，
  25 种故意改坏的实现逐一被它们抓住；未改产品代码（→ [REC-04](experiments/rec-04/README.md)）。

## [0.2.13] - 2026-12-27

- **只有五项证明都在册时才建议完成；回滚让它们作废，而历史一条不丢（#421）。** `experiments/rec-03/` 离线、只读、在钉住的时钟上回放一条有序且只追加的事件流，按业务结果判定交付阶段：实现、合并、部署、每个必需场景都已验证，以及订单号或回执摘要这类结果凭据——每一项都绑定当前在役的提交，所以关于旧提交的证明不算数。缺任何一项都会点名缺了什么、每个阶段被谁挡住，并且不建议完成。回滚把五项全部清零并让该提交退役，于是它无法再被证明，而审计历史保留每一条事件和它当时得到的判定；场景重跑失败会把验证连同凭它读出的结果凭据一起作废。丢了位置、顺序倒退或同一位置两条事件的流整条拒绝，因为缺口里可能正好藏着一条回滚；重投的事件只拒绝它自己、不动任何结论，这正是回放幂等的来源。动作键由事件自身内容决定，回放会重算而不是信任。21 条合成事件流、50 个测试，由 `rust/tests/rec_03.rs` 接入 `make verify`；样本全部合成，不碰任何产品代码。
- **对工作项的认领是带期限的租约，`experiments/rec-07/` 给出它的协议与判定器（Refs #427）。** 每个工作项一个规范的版本化事件流——issue 评论、PR 评论、共享文件、本地镜像说同一种记录——由纯函数按宿主顺序回读：在认领自己的到期时间之前有效，之后进入有界核查，核查结束即可由更高代次重新竞领；已开的 PR 必须接续，旧执行者带着旧代次回来一律拒写。随附 46 个反例与 84 个真实认领历史（脱敏）的回放，`cargo test --test rec_07` 在 `make verify` 里跑它们。没有改动产品命令：拥有写入的宿主仍须自己校验代次。
- **「挂死的子进程不会被等到超过期限」这条测试读的是轮询本身，不再读时钟（#478）。** 它原先断言 1 ms 预算比 0 预算多花
  不到 5 ms，这只在机器空闲时成立：机器满载时，调度延迟会把二十次里最快的一次也推过 5 ms，产品没变，门禁却红了。
  现在轮询把每一次睡眠都交给测试，测试直接读它要了什么：不超过当前的步长，也不越过期限。
- **在当前客户端处理验收规则变更（#486）。** 已登记的 Codex 表单展示发起工作区的全部变更。
  没有表单时，可在 Codex 或 Claude Code 中单独回复批准或拒绝，CLI 会回读决定。
  变更失效时停止审批。Stop 会区分曾经等待和仍在等待，也会追问审批之外能继续的工作。
- **将重要实测留在拉取请求中。** `harness report --pr` 打印 Before / After 区块，`harness report lint --pr body.md` 检查字段。

- **逐个确认测试浏览器已启动（#104）。** 同一任务在不同工作区启动浏览器时，可能误读其他进程的启动标记。
  现在每次启动都等待自己的进程写入状态，再检查各自的浏览器配置。
- **Stop 会追问为什么把工作交还给人（#484）。** 即使没有声称成功，要求人手动执行、无依据地等审批、
  询问是否继续排查等收尾也会触发检查。模型要核实结果、权限和可行路径，继续做职责内的工作。
  只换措辞仍会被追问，沿用原有的停止次数上限。
- **没写层级的任务，签收引用运行记录时也要写出原文，和 `module` 一样（#433）。** 不写 `--layer` 是最常见的建任务方式，
  也恰好是要求最低的一种：空层级被当作 `task`（P5），是唯一一档引用通过的运行记录时不必说明运行里哪里体现了这一项的。
  Agent 自己建的任务默认拿到的是最弱的设置，而流程里没有任何提示。现在没写层级的任务和 `module`（P6）及以上的每一档
  都要带 `--quote`；只有写了 `--layer task` 的任务不要求。层级功能出现之前记录的任务没有 `layer`，同样要写，无需迁移；
  简报、归档和按层要求的基本功仍把空层级当作 `task`（→ [签收](docs/fundamentals.zh-CN.md#签收)）。
- **不读输入就结束的命令，在 macOS 上不再把 harness 一起带走（#450）。** 自从 bridge 和 mirror 的内容改由单独的线程写出，任务召回或
  mirror 命令只要提前结束，就会用 SIGPIPE 杀掉启动它的 `harness done` 等命令。写入时只在自己的线程里挡住这个信号，这在 Linux 上够用；
  macOS 把信号发给整个进程，别的线程就会收到。现在在 macOS 上这根管道不再发出它。那次改动之后，每个 PR 的 macOS 检查都是红的。
- **两种检查谎报自己覆盖了什么的方式，写下来了。** 名字里声明了条件却从不回读它的测试，能失败，但不是按它名字声称的那条路径；而一个为零的计数，可能只是那次搜索根本没看见。前者进了测试阶梯的检查项，后者进了「在哪里能验证一个说法」的反模式（→ [testing](rust/data/playbooks/testing.md)、[verifiable environment](rust/data/playbooks/verifiable-environment.md)）。
- **单项检查回退时只读一次输入。** 输入探针失败时，`harness verify --part` 沿用输入未知的判断，执行整条门禁，不重复探测，也不缓存结果。

- **项目放进工程师主目录：项目注册表、当前项目，以及离开仓库也能用的命令（Refs #327）。** 工程师和任务板是机器级的、跨仓库的；项目是工程师工作的地方，而不是前提。`harness init` 现在会把仓库登记进 `~/.harness/engineers/<name>/projects.json`（`harness.projects/v1`：id、名称、绝对根路径、最近见到，mode 600，锁内写入）。新增 `harness project list|add|remove|use|current`（`project list --json` 会带出 `projects/` 下未登记的仅有状态目录；`remove` 保留状态）以及写在子命令之前的全局 `--project <id>`。解析顺序：`HARNESS_PROJECT`/`-C` > `--project <id>` > 工作目录所在仓库 > 当前项目（根路径仍在时）> 无。只读命令（`evidence list [--all]`、`evidence show`、`lane list [--all]`、`brief`、`board`、`task list`、`memory list`、`record`、`retro`）在 `$HOME` 下按当前项目工作，没有项目时会说明；作用于代码树的命令（`verify`、`prove`、`delegate`、`lane start`、`x`、……）仍需要项目，并指向 `harness project use <id>` / `--project <id>`。`harness integrate` 在仓库外现在照常接入 user 作用域工具，跳过仅 project 作用域的 `dsh` 并说明原因，不再让整条命令失败；显式 `--scope project|local` 且无项目时保留原错误。hook 不变，在未 adopt 的仓库外仍保持沉默。文档：concepts、integrations、cli、configuration（中英双语）。
- **引用被搁置的运行里的原话被拒时，会点名那次运行、原话在它哪一边、以及缘故（#435）。** `--quote` 的原话只在通过的运行
  里查找，于是 `harness dod attest` 对着被搁置的运行自己封存的输出里一字不差的原话，回的却是「在所引的任何东西里都找不到」——
  说的是一个并不存在的引用错误，真正的病因却没说。一个正在记录故意跑红的证明的会话，就这样被支去找一个字符串里的错，
  而那个字符串就逐字躺在证据自己的日志里。现在拒绝会点名那次运行和它被搁置的理由——没通过、输出被省略、在任务存在之前跑的、
  退出码证明不了什么——并说明原话在它的命令还是输出里。没通过的运行会连同它的命令和退出码一起点名，或者说明它超时了；
  通过了但没有出现这些字的运行，也会在后面交代。哪里都找不到时，仍然先点名那些运行，再说原话与所引的东西都对不上。
  失败的运行仍然什么都证明不了，与一条能说明这一项的通过运行并列引用时，仍照旧接受。不带 `--quote` 时，拒绝在列出依据的问题时
  也会给出同样的 id、命令和退出码（→ [签收](docs/fundamentals.zh-CN.md#签收)）。
- **只是包了一层壳、里面跑的什么都证明不了的运行，现在按里面那条命令来读（#459）。** `harness prove -- sh -c 'true # <测试名>'`
  会通过，`output.log` 是 0 字节，而引文的那些字就在它自己的命令行里，于是用该测试名做引文的签收就被接受了——
  而它没有观察到任何东西。读命令的那一层其实早就看到了里面的程序，它返回的是 `["sh", "true"]`；遮住它的是外层的壳
  自己也算一段，而它不在「退出码说明不了什么」的程序名单里，所以整条运行被当成了干活。现在外层的壳被撑开，读的是它带的那条命令，
  `bash -c ':'`、`sh -c 'exit 0'`、`ssh host 'true'` 同理。壳里什么都没有的 `sh build.sh` 跑的是这里读不了的脚本，仍然算数；
  带了真活的 `sh -c 'make verify'` 也一样。在命令行里搜引文这件事本身没改：那是写明的约定
  （→ [签收](docs/fundamentals.zh-CN.md#签收)）。
- **`make verify` 现在检查格式，并且会说明它没在检查哪些文件（#432）。** 门禁对格式只字未提，仓库里也没有任何地方记下「这个 crate 用
  rustfmt 默认格式」——而 f5278adc 其实已经做了这个决定并照做了，只是只写在提交信息里。于是 `cargo fmt`，很多贡献者进仓库第一件事，
  会改写 **249 个文件里的 206 个**（5,080 个 hunk，新增 41,095 行），而门禁判它绿：重新格式化不改变行为，所以没有测试看得见它；
  而在多条分支并行时，这个 diff 和所有分支都冲突，且没有东西可以解。f5278adc 手工格式化过的五个文件，八天内有三个已经漂移回去了。
  新增的 `fmt` part 是棘轮，不是清扫：`scripts/fmt-debt.txt` 记着目前还不达标的那 206 个文件，而这个 part 只对**不在清单上**的
  不合规文件变红——新加的文件，或者本来干净、后来漂移的文件。它在动辄几分钟的 part 旁边只花约 6 秒，不需要任何构建产物，而且在
  rustfmt 缺失或它的输出格式变了的时候会报错，而不是报告「树是干净的」。`rust/rustfmt.toml` 把这个决定记在工具读得到的地方；它写明了
  `edition`，否则直接跑 `rustfmt src/lib.rs` 会按 2015 版处理，把门禁判为不合规的三个文件判成干净。把这 206 个还清是一次需要协调的
  整树改动，**不在**这次改动里：这里没有动任何 `rust/src/*.rs`。实测：没有任何 `max_width` 比默认值更贴合这棵树——100 留下 206 个
  不合规文件，160 留下 243 个——所以并不存在「如实记录当前树」的那种配置（→ [代码格式](CONTRIBUTING.zh-CN.md#代码格式)）。
- **`harness review` 不再把分支合进来的上游改动算成这个任务自己的改动（#443）。** 原来只要任务创建时记下的那个提交比分支点更靠前，改动就从它开始算，
  于是分支为了跟上主干而合进来的每一个提交——主干一动，门禁要求的正是这件事——都落在了这个任务的 diff 里。一个复现里主干多了两个文件、任务只改了一个，
  `harness review -t` 报的是 **3 个文件**，还把别人提交的标题列进了「作者自己说的」；现在报 1 个。现在只要分支点离 `HEAD` 还有距离、还能显出这次改动，
  就以分支点为准；任务创建时那个提交留给在主干上直接干活的情形——那时分支点正落在 `HEAD` 上，什么也显不出来。`reviewed` 验收项的范围、`harness report`
  的 diffstat、风险怎么读一次改动，用的都是同一个 base，所以它们一起不再把别人的文件算进来。另外，分支一旦合过主干，记在任务起点那个提交上的基准测试就不
  再充当「改动前」的那次运行：`harness verify` 会要一次新的，而不是跨着别人的工作比。
- **不读 harness 写给它的那些字节的 bridge 或 mirror 命令，不再活过自己的超时（#450）。** 两个预算都是先取下、再被阻塞着越过：请求是在看时钟的那个线程上写给子进程的，
  而且在读时钟的循环之前，于是一个不读自己 stdin 的命令会把管道缓冲写满，这个写操作就一直等到子进程自己想结束为止。拿一个 `sleep 10` 的子进程在 1 秒预算下实测：
  `[task_recall]` 要 10 秒，而且返回 `Ok`、不报超时，现在 1 秒就结束它。`[mirror]` 的两处等待都在截止期之前——那个写，外加把子进程 stderr 读到头，
  而那个「头」只有子进程退出才会到来——所以一个不退出的 mirror 命令想挂多久就挂多久（同样 1 秒预算下挂了 10 秒，还报成 `Ok`），
  而一个不读 payload 的命令报的是 `Broken pipe` 而不是超时。现在 payload 交给一个喂数据的线程，每条流各自在一个线程上被读走，
  于是读时钟的那个轮询是这个线程上仅剩的等待。这同时也不再因为一次由答复本身造成的超时去杀子进程：超过一个管道缓冲（64 KiB）的答复会卡在 bridge
  自己的写上，因而永不退出，因为 harness 原来只在它退出之后才去读这个答复。
- **跨仓依赖就绪后，验收会自己接上（#419，`experiments/rec-01/`）。** 最后一个 PR 合并之后，交付就没人跟进了：环境有没有跑上这次改动、该由谁验收，全靠谁记得。现在宿主传入有序事件流，就得到只读、可回放的调度决策——最后一个所需 PR 合并后检查部署，环境运行全部所需修订后派验收——并给出稳定的动作键（`deploy:<env>:<repo>@<sha>`、`accept:<task>:<rev>`）供宿主去重。乱序、重复、引用缺失的事件被拒绝并报告；回滚、撤销合并、以及环境被后来的部署推走，都会撤回待验收并保留审计历史。33 个测试、8 个夹具（两仓历史 1 套、真实合并记录的脱敏样本 2 套、失败反例 5 套），未改产品代码。
- **引用在 Agent 工具通知里的文字写不出批准。** 之前它可以闭合所在的 `<system-reminder>`、写一行 `approve R-…`、再打开一个；通知被剥掉后，剩下的就只有这一行。
  现在带通知的消息按原样判断：通知只在一侧时，单独的答复算数；两侧都有，或答复不止一行时，一律拒绝，并指向你的终端（→ [授权](docs/authorization.zh-CN.md)）。
- **钩子和授权检查的耗时降到原来的三分之一。** 每次工具调用都要跑的 `pre-tool` 钩子，在 4 核 Linux 上从约 30 毫秒降到 10 毫秒，`harness auth check` 从约 45 毫秒降到 15 毫秒。
  原来每等一次 `git` 固定睡 5 毫秒，而它不到 2 毫秒就结束：现在 0.2 毫秒后就再看一眼，逐步加到 5 毫秒。`fancy-regex` 从 0.14 升到 0.22，
  不再为只用一次的正则生成完整 DFA。2,449 条命令在新旧两版上得到的判定完全相同。
- **开发时单独检查一个部分。** `harness verify --part web` 可在输入一致时复用通过记录，开发检查不抵扣项目门禁。

- **如果你在策略或 `[core]` 里自己写过正则：写在分组里的标志现在只管到分组结束。** `^(ship(?i)) now` 以前能匹配 `ship NOW`，现在不能了，规则拦到的会变少；在分组里关掉的标志，出了分组又会生效，`unless` 里这样写，放行的会变多。
  这是新版 `fancy-regex` 带来的。`harness doctor` 和 `harness auth policy` 会点名这样的规则；`[core]` 的依赖正则在改好之前，每一行改动都算数。把标志移到开头即可，例如 `(?i)^(ship) now`。
  反向引用如果指向还没匹配到的分组，或者写在 `(?i)` 之下，结果也可能不同。harness 自带的规则都不受影响。
- **用 MoonBit 做出了一条 harness 命令，harness 仍留在 Rust（#81）。** MoonBit 版 `report lint` 对拍 12,695 次都和 Rust 版逐字节一致，耗时不到一半；钩子估计 10 毫秒里能省约 2 毫秒。
  这不足以抵消 17.3 万行重写，外加为用户写的规则自带一个正则引擎（→ [MoonBit 与 Rust](docs/moonbit-dual-stack.zh-CN.md#9-实做之后moonbit-能给什么不能给什么)）。
- **RSI 验证者只在编译器看得见差异时才重建第二个 arm（#439）。** `make verify` 最长的那个 part 是 `rsi012`，1773 秒 part 用时里占
  378 秒，而它两个 pilot 各自 82–87% 的时间都花在 `harness rsi reverify` 内部的 `cargo build` 上：两个 arm 共用一个 target 目录，
  而 `build_arm` 会把导出树里每个文件都 touch 一遍，好让 cargo 永远不能复用另一个 arm 的二进制——于是每跑一次门禁，`harness` crate
  就被完整编译**八遍**，而这些候选的全部改动不过是 `experiments/rsi-012/shared/` 下五个 `.py` 和 `.json` 文件。这些构建所服务的那次
  fold，只要 1.93 秒。现在第二个被构建的 arm 仍然先 touch，然后把每个字节与已构建 arm 相同的文件的修改时间还回去，于是 cargo 恰好在
  它记录过的某个输入真的变了的时候才重建。判断权留在 cargo 手里，这就是正确性论证的全部：被放过的文件——字节不同的、只有一棵树有的、
  它根本没读过的——都比第一个 arm 的二进制更新，因而只可能逼出一次重建，所以复用从不依赖一份手工维护的「编译器读哪些文件」清单。
  那种清单本来就已经是错的：`rust/src` 通过 `include_str!` 伸到 `../../CHANGELOG.md`、`../../install.sh` 和 `../../data/`，
  而且写成了带内部 `..` 段的形式，用前缀判断根本抓不到。`rust/tests/rsi_reverify.rs` 里两个候选改动 `rust/src/main.rs` 的测试，是这
  对测试中「复用一旦出错就红」的那一半——不先 touch 只对齐时间，会让两个 arm 报出同一个 sha256，并把 `accept` 翻成 `reject`——而新增
  的那个只改 `README.md` 的候选，是「复用一旦失效就红」的另一半。`rsi012` 245 秒 → 144 秒，round-2 pilot 260.4 秒 → 141.4 秒，
  都是在空闲的四核机器上单独测的，所有结论未变。issue 排在第一位的那个方向——把 part 拆开让两个 pilot 并排跑——测过了，是死路：
  它们本来就已经并发（245 秒 对 `--test-threads=1` 的 499 秒），拆开最多把地板挪动 4.5%，实际是零。`CARGO_INCREMENTAL=1`
  也测了，更慢（288 秒 对 260 秒）（→ [测试阶梯](rust/data/playbooks/testing.md)）。
- **`harness auth plan` 会说明上限把回滚计划的末尾截掉了（#428）。** 人在批准红线前据以判断的每个字段都被限制在 500 字符，而
  `util::one_line` 截的是**末尾**，所以 `--rollback "<the steps>"` 丢掉的是它最后几步——一份步骤清单按构造就是末尾承重的：让撤销
  完成的那一步正是最后一步。这次端到端地跑了一遍（立案时没有跑过）：一份 559 字符的计划被存成截断在 `verify t…`，说「撤销已完成」
  的那个从句正好被砍掉，而 `harness auth plan` 报告的是一次平常的成功。上限留下的那个 `…` 只说明「有东西结束了」，并不说明 harness
  丢掉了 59 个字符的步骤。现在这个截断在上限遮蔽原文之前、按命令实际收到的文本来度量，并在任何读到这份计划的地方说明：对请示者说，
  因为缩短计划的是他；也对人说，出现在批准通知和 `harness auth show` 里。上限本身没有改动，也没有拒绝任何计划——与 #408 一样，
  上限可以是有意为之，而沉默仍然是缺陷（→ [授权](docs/authorization.zh-CN.md)）。

- **独立检查可并行取证。** 在 `harness prove --jobs 2` 后重复传入 `--check`，各条 shell 命令并行运行、分别留证，回执按输入顺序列出。默认串行。

- **接手阻塞中的任务。** 两种会话简报和 `harness brief --resume` 都显示本轮阻塞时长，提醒工程师先确认所需条件，再解除阻塞并重跑相关检查。
- **用 stdin 喂数据的命令，被切断时会说清它的预算到底有多长（#442）。**
  `integrations::run_with_stdin` 用 `timeout.as_secs()` 格式化超时，而这正是 #434 因为同一个理由从 `util::run_timed`
  里拿掉的表达式：任何亚秒预算都会读成「timed out after 0 seconds」，把最紧的那种截止期说成根本没有截止期。现在它会说
  `300ms`、`1.5s`、`20s`，并保留 `timed out after ` 这个开头——`upkeep::lockfiles` 正是靠它把超时的 git 调用和失败的
  git 调用区分开。它唯一的调用方传的是整整 20 秒，所以错误措辞在模块之外还触发不到：真正活着的是这份缺陷拷贝，而不是它的后果。
  把 `rust/src/` 下每一个轮询循环都枚举一遍，而不是只看 issue 列出的九个，数到的是**十一个**：`testbed::provider::exchange`
  是第十个生产循环，`commands::gates` 测试里一个有界等待则不算同类，两者都落在只扫顶层目录的范围之外。十一个里有两个是有意的例外，
  现在就在它们各自所在的地方写明了理由：`evidence::pump_loop` 用 `poll(2)` 盯着描述符、边读边脱敏写进日志，并在截止期上终结整个进程组；
  `rsi_compare::wait_with_timeout` 把输出写到文件，因此既没有管道要排空，也没有任何东西能被活下来的孙进程攥住，它同样杀掉整个进程组。
  其余几份并不是疏忽：`util::capture_raw` 把 `stdin` 钉死成 `Stdio::null()`，而 `run_timed` 是私有的，于是凡是必须往子进程 stdin
  写东西的调用方，都没有一条共享的路可以在截止期下运行它——十一个里有六个要的恰恰就是这个。
- **实验：把「没有新增证据的重复复查」点出来（Refs #420）。** `experiments/rec-02/` 离线、只读、固定时钟地判定同一验收缺口的复查轮次是否在原地打转：相邻两轮里后一轮没有引用前一轮之外的证据时，判定里带一条 `change_strategy` 提示，写明缺口与这两轮；有新证据的一轮让计数从它重新开始；原样重投的一轮不计轮次；乱序、或同一轮号带着不同内容再到的流整条拒绝。证据条目必须是内容摘要——每次运行新生成的 id 会让每一次复查都像新的。14 条合成流钉住 14 条失败反例（两轮同证据、只有一轮、重置、三轮相同、重复投递、乱序、时间倒退、内容冲突、id 当摘要、缺口交错、子集、旧证据复活、空证据、轮次号不连续）；59 项测试覆盖全部分支、幂等、11 种拒绝原因、只读与固定时钟，23 种故意改坏的实现逐一被它们抓住。一套脱敏真实历史（harness 项目自身的 journal，2026-12-20 至 26：105 个缺口 218 轮）回放得到 113 对相邻轮次，其中 97 对（85.8%）没有新增证据——这 97 对在两轮之间一条证据都没记，46 对落在 `approvals` 与 `contract` 上，这两类验收项自己不产生证据。只是提示：不设门禁、不发通知、不写任务也不写证据，不改产品 Rust 行为（→ [REC-02](experiments/rec-02/README.md)）。
- **检查会改动另一台机器时，`harness evolve keep` 没有得到同意就不会保留它。** 从 0.2.12 起，这类请求要先写清影响和撤销办法，而 `keep` 只把 `pending` 当作未答复，于是没问过人就把检查写进了工具或契约。现在只有请求已批准或已有授权时才继续。
- **`install.sh --source` 能找到不在 `PATH` 上的 Rust 工具链（#416）。** 以前只查 `PATH` 和 `~/.cargo/bin`，所以用 Homebrew 的 rustup、
  设了 `CARGO_HOME`、或只在 `~/.rustup/toolchains` 下有工具链的机器，会被要求去装 Rust。现在这些位置都会查，并跳过低于 1.85
  或无法运行的 cargo。确实没有可用的时，提示会说明找到了什么，以及两条出路：改用不需要 Rust 的 `--release`，或安装、修好 Rust。
- **聊天里单独发出的答复，不再因为客户端附加了上下文而失效（#404）。** 之前 `approve R-…` 会因为客户端附加的内容被拒，而提示只叫你再单独发一次，结果还是一样失败。
  现在，答复独占第一行或最后一行、其余全是完整的上下文块（`<environment_context>…</environment_context>`）时就算数；块里引用的文件写不出答复。很长的消息也不会再让 prompt hook 卡住。
  答复没有生效时，会显示它旁边多出来的是什么，并给出不论是谁写的都能成功的办法（→ [授权](docs/authorization.zh-CN.md)）。
- **你对建议的答复会教给下一次，不靠谁记得敲命令。** 在真实会话里，Agent 会提问、给建议、等你答复，但从不运行 `harness judge take`，你说的话也就没有留下。现在 `harness task block --ask` 里的建议会记在那条提问旁边，答复之后，下次做相近的工作时两者一起带出来：当时建议什么，以及你的原话。`harness growth` 和 `harness retro -t` 也会列出（→ [基本功](docs/fundamentals.zh-CN.md#记下判断)）。
- **轮次重新计入子 Agent 的用量（#193）。** Claude Code 把子 Agent 的调用写进会话转录旁边的单独文件，而轮次计量只读转录本身，
  所以账本和上限都漏了这些调用。现在两处都读，每次调用只算一次。`harness economics usage` 的报告原本就包含它们
  （→ [经济账](docs/economics.zh-CN.md)）。
- **挂住的子进程只花 `util::run_timed` 承诺的那么多时间，不到一秒的超时也会说清预算有多长（#406）。** 这个函数自己的文档注释把这条保证
  记在排空线程名下——「两个流由辅助线程排空，父进程同时等待，所以挂住的子进程最多只花掉这个超时」——而超时这条路径随后**正是去
  join 了那两个线程**，而它在那里又把线程读到的东西丢掉。注释点名作为保证来源的机制，恰恰就是破坏这条保证的机制。在动任何代码之前
  先做了拆解：4 核机器上 40 个并发调用方，旁边再挂 32 个忙循环，一个只给 0 ms 的挂住子进程，1600 次平均超出预算 **386.8 ms**；其中
  join 那两个排空线程占 **256.3 ms（66%）**，启动子进程占 **121.3 ms（31%）**，回收它占 9.2 ms（2%），而那个 5 ms 的轮询睡眠占
  **0.0 ms（0%）**——在这个预算下循环根本一次都不会睡。同样负载下 10000 次被杀死的子进程里，轮询最多只迟到 **19.6 ms**，平均
  2.3 ms：有负载时睡眠从来不是主因，而机器空闲时它是全部主因，且上限只有 5.1 ms。那个 join 不只是慢，而是**没有上界**：比被杀死的
  子进程活得更久的孙进程会一直占着 stdout 的写端，于是 `read_to_end` 永远读不到 EOF——面对一个睡 5 秒的孙进程，200 ms 的预算花了
  **5.00 秒**，而一个永不结束的孙进程就是永不返回。现在这两个线程被留着自己结束，死掉的子进程那一端管道一关它们就结束；轮询也不再
  睡过截止时刻：固定 5 ms 的步长既兑现不了任何短于它自己的预算，也会超出每一个不是它整数倍的预算，而调用方按剩余时间算出来的预算
  就没有一个是整数倍。两处合起来，把两个版本交错放在同一批 worker 里跑（这样谁也不会碰上更清闲的机器），这种负载下挂住子进程的
  超出量从中位数 **109.0 ms 降到 14.2 ms**，p99 从 977.5 降到 565.2 ms，实测最差值从 1447.2 降到 915.2 ms。**被刻意保留不动的是
  spawn**，它仍然在取截止时刻之前执行。把它算进预算这件事也实测过，结论是无所得：代价本身就在创建进程，挪动截止时刻只是把一次慢
  spawn 改称为一次超时。把 spawn 算进去之后，47 ms 预算下的 `git` 在 1600 次里被切断 **565 次，而不是 194 次**，一个什么都不做的
  子进程（`true`）也会在 300 ms 的预算下被杀掉，只因为光是它的 spawn 就花了 344 ms——与此同时超出量并不比不改更好（中位数 11.9 ms
  对 14.2 ms，p99 与最差值还更差）。`upkeep::lockfiles` 把「被切断」读作它唯一不能当成答案的沉默，所以为了一无所得而把这种情况
  几乎变成三倍，是划不来的交换。因此文档注释是**被重新表述，而不是被完全兑现**：这个上界管的是等待子进程，启动、杀死和回收它都在
  上界之外，注释现在就这么写。用 `timeout.as_secs()` 拼出来的超时信息把每一个不到一秒的预算都报成「timed out after 0 seconds」——
  恰恰是截止时刻最紧的那些预算——现在它会写成 `300ms`、`1.5s`、`60s`；开头的「timed out after」不变，因为
  `upkeep::lockfiles`、`leases` 和 `integrations` 都是靠找这几个字来判断子进程是不是被切断的。三个测试，每一个都先在改之前的代码上
  跑红过。在 harness 自己用的预算上这个缺陷仍然是潜伏的：3 秒预算下，400 次 `git` 调用两个版本都是 0 次被切断。探针、运行脚本和
  每一行原始数据都在 `experiments/406-run-timed/`。

- **会话关于自己后台命令的通知，不再被记成人发来的消息（#405）。** `harness done` 没法从一条后台命令里关掉任务，因为跑它这件事本身
  就制造了挡住它的那个条件：完成定义要跑 `make verify`，超出了 Agent 工具的前台时限而被挪到后台；工具随后播报它跑完了，收件箱把这条
  播报记成 `M-n`，而只要还有未分类的消息，`inbox` 这项验收就不通过——于是**下一次** `harness done` 被拒，而它在被拒的同时又产出了
  `M-n+1`。Issue 里这个圈转了四遍。让它成为一个圈、而不是漏掉一种情况的，是 `strip_system_reminders` 自己文档注释里写下的那个前提：
  *「子 Agent 报告与后台任务通知只会裹在那些标签里到达，在这里会变成空。」* 这个函数只匹配 `<system-reminder>…</system-reminder>`，
  是那句话忠实的实现；是那句话对线上格式不再成立了。一条跑完的后台命令是以**两个并列区块**到达的——前言在 `<system-reminder>` 里，
  `<task-notification>` 在它**旁边**，而不是在它里面——所以通知活过了这次剥离，`add` 把它记了下来，而前言已经没了。**嵌套**在 reminder
  里的通知一直都被正确剥掉，这正是为什么那个显而易见的补丁是错的、也正是为什么 Issue 一个方案都没提。现在前提被改写成数据实际的样子：
  每一个注入的区块，不论它在哪儿——独自一个、嵌在里面、还是挨着人写的话——都会被移除。
  挡住的那一半（`tasks.rs`）**没有改动，它也不是缺陷**：只要还有人的消息没分类就不许关闭，这正是项目要的规则，它只是在一条本来就不该
  存在的记录上正确地执行了它。只在那一个读取方上过滤通知形状的文本，会把错误的记录留在 `inbox.jsonl` 里给其它每一个读它的人——会话简报
  的等待行、stop 关卡、`harness inbox list`——而这正是这个仓库已经被咬过两次的形状：一个写入方和一个读取方在某个子串上达成一致，而这份
  一致被当成了彼此的佐证。这次改的是写入方，于是每一个读取方都因为同一个原因而正确。
  匹配范围是**刻意地、克制地**放宽的，它**不该**碰到的那些情况由一个测试盯着，而那个测试在旧的窄匹配上同样通过：散文里提到的标签名
  （没有尖括号）、开了却从没闭合的标签、只是开头一样的更长的标签（`<task-notifications-policy>`）、属于人自己素材的别的工具的区块
  （`<pasted_content>`、没有被包起来的 `<agent-message>`），以及被**另一个**注入标签的闭合标签收尾的开标签。最后这一条，正是每个标签
  都用自己的模式去对自己的闭合标签、而不是用一个覆盖全部标签的或分支的原因：或分支会匹配上
  `<system-reminder>…</task-notification>`，把人写在中间的话一并吞掉——一个吃得更多的剥离器，是同一个地方的另一个缺陷。
  有三个测试在未修的剥离器上是红的，另有两个是在改动两侧都绿的不变量。
  Issue 里写的那个脱身办法——把 triage、checkpoint 和 `done` 合成一条前台命令——现在不需要了，而这一点要紧：它从来只在关卡塞得进
  600 秒前台上限时才管用，而 `make verify` 一直要跑 360–411 秒：测试套件一长，这个缺陷就正好跟着变糟，再多一个慢测试就会变成
  「根本没法从一个会话里关掉任务」。
- **教训不再悄悄丢掉它的规则，两条教训也不再塌缩成一次假的重复（#408）。** `harness lesson add` 要的是「哪里错了，以及防止它再发生的规则」，
  却把文本截到 400 个字符，切掉的是**结尾**——按它自己帮助里给的顺序，结尾正是规则。而且什么都不说：一条 900 字符的教训，命令打印的
  还是 40 字符那条会打印的同一行。现在它会报告这次截断，说明被切掉的是哪一半、以及怎么核对，这样一条没有补救办法的教训在写下的当时
  就看得见，而不是等到下一个人去读存储时才发现。上限本身没有改——教训就该简短——这里也不对该不该调高它下任何判断。
  更糟的那一半更安静。教训按摘要去重，而摘要取的是**存储后**、也就是截断之后的文本。于是两条共享一长段诊断、只在结尾的规则上不同的
  教训会截成同样的 400 个字符，第二条被记成第一条的再次出现——`L-1 came back (seen 2 times)`，而这两条从来就不是同一条教训。
  再次出现正是 `harness lesson promote` 据以行动的证据，所以这个存储不只是丢了文字：它伪造了一次并未发生的重复，然后建议据此行动，
  而这是任何一行警告都挽回不了的。现在摘要取的是**写下时**的教训，两个截断点都是如此——`learn`，以及教训从另一位工程师那里到达所走的
  `give_lesson` 这条路。对于不超过上限的每一条教训，这都是空操作，因为 `lesson_digest` 本来就会把大小写和成串的非单词字符折成一个空格，
  所以它只改变那些本会被截断合并掉的教训。
  六个新测试里有四个，已经在同一次构建中被证明对改动前的行为是红的：保留新测试和新辅助函数，只回退那三处行为改动。它们把存储与
  **命令实际收到的文本**相比，而不是与存储自己持有的内容相比，并且把 `lessons.jsonl` 当文件直接读，而不是通过 `harness lesson list` 读：
  列表忠实地回显存储，而存储里本来就是那个被切过的字符串，两者因为同一个原因而一致，所以一个跨这两者写出来的检查，会在一条坏掉的
  写入路径上永远通过（→ [概念](docs/concepts.zh-CN.md#记忆与教训)）。

## [0.2.12] - 2026-12-26

- **Orca 用户重新能收到新版本。** 发布标签里带了安卓应用的 `gradle-wrapper.jar`，Orca 的插件目录不收二进制文件，因此拒绝了
  0.2.9 和 0.2.10，而且只写在它自己的状态文件里。现在发布标签不再包含安卓应用，它和实验数据一样只留在 main；
  CI 在每个 pull request 上运行的 `scripts/orca-release-tree.sh` 也会拒绝 PNG、JPEG 图片以外的二进制文件。
- **签收绑定所看内容的版本，项目项可以声明签收人，授权请求写明批准人（Refs #234）。**
  承接 #381 的签收人项。签收记录现在保留签收时所看的内容版本——项文字、所声明的签收人与被评审文件快照摘要的摘要——以及提交；因此改了项文字或被评审文件，签收即失效、该项重新打开，在 git 仓库之外也一样（那里提交说明不了什么）。`harness task new … --dod "<item>" --signer "<谁>"` 在创建时给任务的验收项写上签收人；项目的 `[[dod.item]]` 可写 `signer = "<谁>"`（带不带 `run` 都行：只有 `signer` 时凭签收关闭，签收记录保存在任务上；由人在自己的终端或已登记渠道运行 `harness dod attest <项 id> --evidence "…"` 签收，Agent 会话会被拒绝）。`harness dod list`、`harness task show`、交接、`harness dod check --json` 和 `harness board --json` 展示签收人与签收记录。`harness auth list --all` 与 `harness auth show` 打印答复人（`answered by <名字>` 或 `unverified (未核实)`），长期授权记录使其生效的那次同意的批准人（或 `by` 为 unverified），`[auth] channel_identity = { name = "Li Si" }` 给已登记聊天桥一个可记录的身份；说不出名字的渠道、以及没有 `by` 的旧记录，一律读作未核实，绝不猜测。项目项的 `signer` 与它的命令一样受保护：改动它要等人同意。没有声明签收人的项和旧记录行为不变。
- **`harness checkpoint --next "<line>"` 会写下一步，不只是写日志行（#267）。** 在此之前没有任何命令往「## Next steps」里写：
  `harness checkpoint -m` 追加到日志，而接手的人最先读的那一行——我现在该做什么——只能手改 `HANDOFF.md` 才写得进去。`--next` 会写它，
  放在那个标题下的**最前面**、原有内容之上，并照旧追加带日期的日志行，两半在同一把锁里完成。那个小节里人写的东西按原顺序留着；
  模板自己那行斜体会去掉，因为它是模板的，不是人写的。`--next ""` 是拒绝而不是忽略——写一行空的，正好绕开那个本来就是为了逼人
  写出它才存在的检查。会话简报本来就把这第一行显示为 `Next:`，所以你写什么，下一次会话看到的就是什么。交接里哪个才算
  「## Next steps」，现在只在一处认定（`heading_at`）：**托管区块以下**、独占一行的那个标题，而不是区块里提到的这几个字。拿这个选项在
  一个目标里正好写着这个小节名字的真实任务上一用，就以最难堪的方式撞见了这个区别——那一步被写进了 `**Goal** — …`，真正的小节还留着
  占位文字，而带着同样毛病的读取方从错误的地方报出了它，于是掩盖了「什么都没写进去」。读取方和另外三个定位小节的写入方
  （`insert_before_log`、`insert_after_heading_block`、`replace_section_placeholder`）也都改走这一处，于是一个谈论自己交接的任务，
  再也不会把那份交接拦腰截断。严格不等于死板：标题行末尾带着空白——手工改动会留下、很多编辑器又会顺手去掉的那种——仍然算这个标题，
  而且在它上面写入新行时，它自己那几个字节原样保留。没有这一条，人明明写了下一步，读取方却报**根本没有下一步**，写入方还会在人的
  小节旁边另起一个「## Next steps」；两种情况都由测试盯住，而这些测试在改之前的匹配上确实是红的。现在每一个读取方也都改走这一处：
  小节摘录、日志行、责任人表格，找标题的方式都一样；`harness checkpoint` 判断一份交接**有没有**日志标题，也按同一条规则，
  而不再看这几个字有没有出现在文件里的某处。那个摘录读取方正是好几条完成定义用来判断「小节写了没有」的依据，于是一个目标或验收
  条件里自己写着某个小节名字的任务，可以靠区块对它自己的引用来满足它自己提出的那一条——目标里写了 `## Scope`，就被当成写了一个
  根本没人写过的 Scope 小节。`replace_section_placeholder` 在 #409 里被点名共用这段算术，现在也会保留标题行末尾的空白，
  而不是用两个换行把它替换掉：这是最后一处人写的那一行被悄悄改掉的地方。六个测试，每一个都先在改之前的代码上跑红过。
  **这是 A5 目标第 3 条的
  前置，不是目标本身**：没写下一步就放下任务，现在仍然放行，因为要打开那个拒绝，就得把这一行写进黄金语料里每一个会暂停或阻塞的
  夹具（→ [概念](docs/concepts.zh-CN.md#交接)、[A5](docs/requirements/A5-task-handoff.zh-CN.md)）。

- **只被 git 忽略的内容弄脏的工作树会归还，并在归还信息里说明（#182）。** harness 用自己的话给出的承诺——有未提交工作的工作树会保留——
  从来没有覆盖 `.gitignore` 点名的内容，也没有任何地方讲过这件事。这次是实测，不是读代码：一个只有 `target/` 变脏的真实工作树被删除了，
  只有一个被忽略的 `secrets.env` 变脏的也被删除了；而同名同内容、只是未被忽略的未跟踪文件，则拦住了它的工作树。这条线**有意**保持原位。
  若让被忽略的内容拦住工作树，任何构建过的检出都再也回收不到任何东西——`target/`、`node_modules/`、`.venv/`；而且没有任何信号
  （包括 `--porcelain --ignored`）能分辨陈旧的构建目录和手写的 `.env`：两者都只是「这里有一条被忽略的路径」。所以 harness 听你自己的
  `.gitignore`，不去猜你想留哪些被忽略的文件，但不再默不作声地删掉它们：`worktree removed (2.0 KB, with 1 path git ignores)`。
  一个测试把两边都钉住，后来的人就不会把这条边界当成疏漏（→ [概念](docs/concepts.zh-CN.md)、[H3](docs/requirements/H3-reclaimed-environments.zh-CN.md)）。

- **你纠正过的建议不会再丢。** 你说「不对，应该这样」，`harness inbox triage` 会点出正在等你答复的那条建议，并给出记下答复的命令。同一个岔口你在两个以上的任务里改过，以后任何工作走到那里都会带出来，不再只靠标题相近。`harness growth` 把它们全列给你看，到第三次会问里面是不是有一条可以传下去的规矩（→ [基本功](docs/fundamentals.zh-CN.md#记下判断)）。

- **手动运行 `harness gc --auto`，会说出还留着什么（#388）。** 没能归还的工作树要歇一小时，这期间再运行，以前什么也不打印，看上去像没事可做。现在会写明留着什么、为什么、何时再试。hook 会丢掉这些输出，所以会话里不会多出任何提示（→ [概念](docs/concepts.zh-CN.md)）。

- **测试 playbook 现在讲了：各分支各自绿，不等于合并后的那棵树绿。** 两个各自通过的分支并没有测过把它们合在一起的那棵树；促成这条的正是没人去看的那种情形——两边改了同一个文件、git 无冲突地合并了它，而没有哪个分支自己的门禁同时装着两处改动，于是那里真丢了东西，会在几个诚实的绿色门禁背后以绿色进入 main。

- **lanes 测试现在会说出它走的是两种失败中的哪一种，也不再去空等一份不属于它的耐心。**
  `two_tasks_are_worked_on_apart_and_each_result_is_told_once` 在 main 唯一的一次 ARM 验证上变红
  （`verify and installer (macOS)`，提交 `059cdd9`，job 160310218599），**而 panic 信息是空的**：一句
  `assert!(!said.contains("KEPT") && Instant::now() < end, "{said}")` 把两个互不相干的原因压在一起，
  而那段文字只描述了其中第一个，真正触发的却是第二个。在 Linux 上以同样的特征复现了——让一个进程把工作目录停在
  lane 的工作树里，5 次跑 5 次在 66 秒后变红，信息为空——随后从失败留下的租约里读了出来：一次钩子自己的
  `gc --auto` 在开跑一秒后发现工作树被占用，打印了 `KEPT`，把 `kept: process N works there` 写在租约上，
  并将这个租约搁置一小时（`reclaim::RETRY`）；此后循环发出的那 550 多次 `gc --auto` 全都什么也没打印、
  什么也没回收。**那 60 秒的预算从来不是原因，调大也救不了**：一小时之内没有任何东西会回收那个租约。
  现在循环改为从 `harness lease list` 读出这次搁置，而不是把它等完；又因为 `--auto` 的耐心并非故障，
  而产品承诺的是「已关闭任务的工作树会消失」，于是它用 `harness gc --all` 去要，并要求它必须交还。
  三条出口每一条都说出自己是哪一条，并带上 gc 给出的理由。在占用者在场的情况下 10 次全绿，用时 10 秒而非 66 秒。
  与上面那条 upkeep 预算同属一族（Refs #371）。
- **描述旧代码的交接，放下任务时不再蒙混过关（#267）。** `harness checkpoint` 现在会记下写这条记录时内容的摘要——只有摘要，没有
  文件名，存在记录旁边的 `handoff-content.json` 里。只要内容在那条记录之后变过，`harness done`、`harness task pause`、
  `harness task block` 就会拒绝（退出码 2，什么都不改）。git 以内容命名树，所以把记录描述的内容原样提交**不算**改动，仍然通过；
  没有记下摘要的记录也不算过期。干活途中什么都不变——Stop 钩子以 `Note:` 说一句，完成标准里的 `handoff` 项原样不动，所以途中的
  `harness verify` 不会被拦住——`harness task export` 会提示但照样写出任务包，因为任务常常正是因为知道它的 Agent 已经不在了才被
  导出。暂停进行中的任务仍然先是人的决定：那个拒绝不会被抢话。两头都验过：在 `01eeaf0` 上，同样这三个放下命令，拿着写在两次提交
  之前的记录照样通过。**这次没有做：** A5 的另一半——未完成的任务必须写明下一步。读取那一环在
  （`handoff::next_step_text`，会话简报现在也共用它），拒绝也写过，但没有任何命令会写那一行——`harness checkpoint -m` 追加到日志，
  不写进「## Next steps」——于是它拒绝了一个暂停却无从满足，仅此一项就让黄金语料里十五个录制用例变红。它得先有
  给 `harness checkpoint` 加 `--next` 之类的选项（→ [概念](docs/concepts.zh-CN.md#交接)、
  [A5](docs/requirements/A5-task-handoff.zh-CN.md)）。
- **任务包会带上交接里提到的证据，带不了的会说是哪个（#268）。** 导出此前只读任务记录，于是只写在交接正文里、记录里没有的证据
  编号，就成了一个背后什么都没有的编号跟着走：接收方读到它却打不开，而两个命令都一声不响。现在导出也读交接，并把那些记录带上
  ——`meta.json`，加上 `--with-logs` 时还有原始日志；本工程师的存储拿不出来的编号，会作为「未携带」连同原因写进任务包，导出时说
  一次，导入时再说一次。**任务记录**引用、而存储里没有的编号，仍然让导出失败，因为那是发送方自己的声明；只在交接里提到的则不会，
  因为那通常正是任务被导出的原因。新字段出现之前写的任务包照样能导入，而且导入会自己读它的交接，所以它的接收方同样会被告知。
  两头都验过：在 `01eeaf0` 上，任务包里只有任务记录自己的编号（→ [概念](docs/concepts.zh-CN.md#交接)、
  [A6](docs/requirements/A6-workspace-sync.zh-CN.md)）。
- **`harness handoff --check` 本来就拒绝一切绝对路径链接目标和跳出工作区的链接（#269）：已核实，未改动。** 这个检查对着代码读过，
  也用真实二进制在临时工作区里跑过：`/data/shared/x.txt`、`/etc/hosts`、`/srv/x`、`/usr/bin/python3`、`/workspace/app` 和
  `//server/share` 在正文里都会被报出来；以 `/` 开头的链接目标不论根目录一律拒绝；指向真实存在的 `../outside.md` 的链接，会以
  「解析到工作区外」拒绝；而 `/api/orders`、`/v1/users` 这类路由通过。它在 0.2.10 就已发布，五个测试原样通过；是 issue 没关，不是
  行为缺失。
- **读不到祖先链的进程不再被发信号。** `leases::never_signalled` 会拒绝 1 号进程和自身所有祖先进程，向上走到
  `MAX_DEPTH` 层仍看不到头时也会拒绝——但走到某个根本读不出来的进程时却不会，而这正是祖先在遍历途中退出、
  或 `/proc` 不作答时的样子。这样一个缺口之上的进程从未被看见，所询问的那个进程完全可能就是本命令自己的祖先；
  harness 却把没看见的部分当成空的，放行了这次信号。现在它改为保留该租约，并说出是哪个进程不作答——这正是
  `auth.rs` 早已对两种不完整遍历一视同仁的处理方式。保留的租约一小时后会再试一次，而发错的信号收不回来。
  来自把 issue #182 的验收标准与 #253 实际交付的内容逐条比对（Refs #182）。
- **有未提交改动的工作树被保留，是因为 harness 自己这么规定，而不是因为 git 碰巧这么做。** `harness gc`
  承诺不动这样的工作树，它也确实没动——但那只是因为 `release_worktree` 调用 `git worktree remove` 时没带
  `--force`，于是这个承诺架在另一个工具的默认行为上，而 `--force` 就能关掉它，将来的 git 也可能改掉它。
  现在 harness 自己读 `git status --porcelain` 并保留租约，说明有几个路径未提交；读不到状态时同样保留，
  因为没有证据就不回收。这道检查紧挨着「所在提交没有任何分支或标签指向」那一道，后者本来就是 harness 自己的。
  新增测试把「拒绝」和「把同一个工作树的改动提交后即可回收」配成一对——单看任何一半都抓不到 `--force`
  重新溜回来——并新增 golden 用例 `leases/release-worktree-dirty`，这是 17 个 `leases/*`
  用例中第一个覆盖此行为的（Refs #182）。
- **成本为 0 的检查，RSI-015 策略现在叫得出名字了。** `pilot` 前面的两道门都要求 token 数严格为正，于是「下一步有用的动作不花钱」
  ——重放冻结语料、重算已发布的报告——在策略里没有合法形状：`budget_check` 判它 `pilot_invalid`，整次调度随后被归到
  `missing_evidence`，也就是把一次免费的验证记成了「未验证」。两个真实决定撞上了它，并且都如实上报而不是绕过去
  （`experiments/rsi-015/cases/rsi-002-round-2/`、`.../rsi-005-three-rounds/`）。现在两个上限同时为 `0` 就是「这次检查不花钱」的
  登记形状：理由 `zero_spend_pilot`，不预留、计划里的任何一步都不在它下面跑，账本也完全不读——因为那之下的每一道门都是花钱的门。
  0 在两条轴上意思相同，所以 `0` token 配 `500` micro-USD 会被拒：不许任何人从一次免费检查里读出一笔花钱的额度。
  `plan.reserve_tokens >= 1` 原样保留，而且 issue 说它拦住了这两个案例是不对的：两个案例都为免费检查之后的那一轮登记了真实预留
  （13,000,000 与 14,000,000 token），所以真正触发过的只有 `pilot.max_tokens >= 1`。`experiments/rsi-005/loop.py` 本来就不会在 0
  上限下预留任何东西（0 里装不下任何预留），但它把这件事记成 `cap_would_be_exceeded`——读起来像「先试把额度用完了」，而不是
  「从没要过额度」；现在记成 `zero_spend_pilot`。三份把这里称作策略缺口的记录都带上了日期补记，并且有一个测试断言这些补记在场，
  因为写在 issue 里的指针没有任何东西会检查（Closes #365）。
- **验收项可以声明签收人，Agent 不能代签。** `harness dod add "<item>" --signer "<谁>"`
  记下由哪个人或角色的话来关闭这一项。在 Agent 会话里对这样的项执行 `harness dod attest` 会以退出码 4
  被拒绝，并说明该找谁；同样能关掉它的另外两条路——`harness dod waive` 和 `harness dod rm`——一并拒绝，
  于是没有他们，`harness done` 关不掉这个任务。用的是产品里本就存在的那套判断（`is_agent`
  加上已登记的渠道，`harness auth approve` 和任务包敏感内容放行都用它），收窄到单个验收项，而不是新造一套机制。拒绝发生在证据检查之前，未签收的项在 `harness dod check` 里读作
  「waiting on <谁> to sign it off」：先被问证据，Agent 会去找一次运行来引用，而它该做的是去找一个人。
  签收记录保留被当作签收人的身份、渠道、时间，以及他们看到的那个提交；签收之后的提交会让该项重新打开，
  并指出两个提交；而当这里的提交根本读不出来时，判定为拒绝而不是当作「没变」——这正是
  `lineage::Stop::Unread` 在 `auth::agent_origin` 里的形状：读不全的进程祖先同样不被当成人。身份只从渠道读出——终端代表这个主目录的工程师，聊天桥谁也不代表——无法确认时写成
  `unverified` 而不是猜测；已答复的授权请求现在也以同样方式记录批准人（`via` 旁边的 `by`）。
  没有声明签收人的项行为完全不变，旧记录逐字节不变。在同一系统用户下这能证明和不能证明什么，写在
  [授权](docs/authorization.zh-CN.md#它拦不住什么)里：它让 Agent 必须开口说，而不能悄悄做掉，
  但它不是「那个人确实签了」的证明。每一处检查都被逐一删掉验证过，每一次对应的测试都变红（Refs #234）。
- **简报的 upkeep 查看改用 3 秒预算，而超时的那次查看不再算当天的查看。**
  `an_old_lockfile_is_named_with_its_commit_and_the_ones_nobody_keeps_are_not` 的沉默，原因是
  `upkeep::brief_line` 只给这次查看 300 毫秒，而这个预算要覆盖三次 git 调用——在争用之下，三次装不下。
  在一台高负载机器上测了 2736 次查看：单次调用中位数 51 毫秒、99 分位 167 毫秒，三次合起来观测到的最差值
  462 毫秒，其中 53 次（1.9%）耗尽了预算——此时这次查看报告「没有待办」，于是简报对一个
  `harness upkeep` 在同一时刻就点得出来的锁文件只字不提。那 54 次拒绝全部是超时，没有一次是别的 git 故障；
  所以先前为这个预算开脱的探测——60 次 git 调用、最大 71 毫秒——是拿一个中位数量级的余量去挡一个尾部量级的故障。
  预算现在是 3 秒：约为观测最差值的六倍、`PATIENT` 的二十分之一，而且它是上限而非开销，因为空闲机器上这三次
  调用一共约 20 毫秒。另外，因为没时间而被切断的那次查看不再算作当天的查看：`told.looked` 保持原样，
  于是下一个会话会重新查看，而不是让一个高负载的瞬间买走一整天对真正到期的 upkeep 的沉默。
  同一负载下的 A/B，各 400 次：300 毫秒下失败 13 次，60 秒下 0 次；修好的代码在三档负载下共跑 700 次，
  0 次失败（Refs #371）。
- **`harness economics score` 不再因为任务快到期就判一个长任务失败。** `clock_ok` 过去按任务*剩余*时间挑选墙钟预算，
  再拿它跟任务创建以来*已用*的时间比——这是两样不同的东西。一个三天的任务一进入最后一小时，就要按一小时的 blitz 预算受审，
  无论进展多好都打出 `clock=FAIL`；而已经关闭的任务仍按当前时刻挑选模式，于是时间越往后走，它的分数越漂移。现在预算的模式
  取自任务规划的总时长 `deadline − started`：它在任务创建时就固定下来，使判断在截止时间逼近时保持不变；超过截止时间本身
  即为失败，这是只看总时长抓不到的；一切与时间有关的量都按任务关闭的那一刻计算，已关闭任务的分数就此定下，一年后读到的还是
  同一个。Score 新增 `wall.budget_mode`、`wall.overdue` 和 `wall.clock_basis`；当基线是按旧口径保存的时，
  `harness economics diff` 会把 `clock_ok` 排除在比较之外并单起一行说明，而不是把口径的变化读成任务的趋势（Closes #271）。
- **阻塞指明它的请示，过期的请示要求一个动作（#270）。** `harness task block --ask <id>` 把阻塞关联到承载它的已发请示；停止闸门会拦下没指明已发请示的阻塞，所以发一条不相干的请示不再能换来放行（草稿、未知、已答复或已撤回的请示会被 `task block` 拒绝）。请示过了 `by` 期限要求一个动作——`harness ask followup <id> --note "…"`（可带 `--by`）、`harness ask reschedule <id> --by <when>`、`harness ask answer` 或 `harness ask withdraw`——由下一次检查（停止闸门或简报）点名一次，并记在请示上（`reminded_by`、`reminded_at`），该期限不再提醒。新期限到期前不出声。没有请示也没有阻塞的任务不受影响。
- **`harness ask send` 不写编号时发出任务的全部草稿（#270）。** 以前帮助说会发出全部草稿，实际却回答“no ask in this task”；写了编号时行为不变。
- **`harness ask followup` 和 `harness ask reschedule`。** 跟进已发出的请示（联系了谁、对方说了什么，并可用 `--by` 约定新期限），或单独约定新期限；旧期限不再提醒，新期限到期后提醒一次。
- **核心路径的依赖行没有你的同意不能关闭任务（#266）。** 声明 `[core]` 后，shell 或编辑工具增删的依赖行通过新的完成标准项 `core-deps`
  挡住每次停止和 `harness done`，直到批准、长期授权或你的已归类消息覆盖它。授权写明文件和行（`core-path:<文件>#<摘要>`），
  三个不同行的同意不再累加成覆盖整个项目的授权。此前靠计数得到的项目级授权保留记录但不生效，`harness doctor` 会点名。
  `harness auth grant owner-decision --scope core-path`（或 `--scope core-path:<文件>`）仍可由人写出宽授权。
  `harness auth approve`、聊天里的确认语、`harness auth list` 和 `harness auth grants` 现在写明覆盖什么——这一行、收件人，
  或共享改动的目标——不再说「正是这一件」。没有 `[core]` 的仓库不会被问，也不会多出这一项（→ [配置](docs/configuration.zh-CN.md)）。
- **实验：导出版本化的组织验收包并导入空白工作区（Refs #159）。** `experiments/org-x1/` 把已批准复用的验收资产（验收契约、规则、检查和回归案例）打成一个版本化 Org Pack 包，记录 id、版本、来源组织、适用条件、维护者和撤销方式，并对清单与每个条目计算 SHA-256 摘要。默认排除原始日志、客户数据、凭据、授权记录和旧通过结论，每份被排除的文件都带类别与理由；未批准或批准后被改动的资产不会导出，载荷中有敏感内容时导出直接拒绝且不回显原值。导入空白工作区后用真实二进制（`harness prove`）重放回归案例；被篡改的包与版本冲突（同版本不同摘要、降级）一律拒绝且不改动已安装树，重复导入是同一状态摘要的 no-op，新版本原地升级。仅离线实验，不改产品 Rust 行为（→ [ORG-X1](experiments/org-x1/README.md)）。
- **跨机器的只读团队进展汇总，默认不含个人排名（Refs #237，SCN-06）。** `harness summary export` 预览（默认不写文件）或导出本工程师的未完成事项、截止时间、阻塞、待决定事项和证据编号（`harness.team.summary/v1`）；`harness summary merge <文件...>` 写出一份按延期风险和待决策排序的文件，标出每份来源的 `generated_at`，较早于 `--stale-after`（默认 `24h`）的来源标为不是最新。不含按人统计的拦截、纠正和消息数量，也不含消息原文；常见敏感值会被脱敏；只有文件，不引入常驻服务或数据库（→ [跨机器的团队进展汇总](docs/concepts.zh-CN.md#跨机器的团队进展汇总)）。
- **Codex 升为 `enforced`：已在真实客户端里看到闸门触发（#196）。** `scripts/codex-gates.py` 用脚本扮演的模型运行真实的 Codex CLI，不需要账号，CI 也会重复这项检查。**如果你用 Codex：** 用 `/hooks` 信任这些 hooks 之前，什么都拦不住；没有信任时 `harness doctor` 现在会提醒（→ [集成](docs/integrations.zh-CN.md)）。
- **按任务和层级查看用量（Refs #193）。** `harness economics usage` 列出 Token、成本、时间和返工次数，Claude Code 和 Codex 的主会话与子 Agent
  都算在内。工具没报告的写未知；已知的达到 90% 才给 flash 占比。`harness retro` 用一行写出占比，并点名编辑全留在旗舰上的任务。
  `harness drive` 各轮的耗时现在计入总时长。不做自动路由（→ [Token 效率](docs/requirements/A3-token-efficiency.zh-CN.md)）。

- **时间模式给出的是上限，不再只是建议（#195）。** 后台通道数、等人时长和额外检查用时都在一张表里，项目用 `[time.<mode>]` 修改。
  等待到时提醒一次，`harness auth wait` 也在那时返回给 Agent：走可撤销的方案，或把任务标为受阻，绝不当作同意。写了 `further = true` 的
  `[[dod.item]]` 可以因时间不够而不跑，并写明 `NOT RUN`；其余的总要跑，超期也一样。必过检查需要的时间超过剩余时间时，人会收到通知
  （→ [时钟](docs/concepts.zh-CN.md#时钟)）。

### Fixed

- **没写 `--ask` 的阻塞不再能通过停止闸门。** 只用 `--reason` 和 `--need` 记录的阻塞仍会被 `harness task block` 接受，但停止闸门会一直拦到它指明一条已发请示（`--ask <id>`）。**如果你依赖旧行为：** 先发请示（`harness ask add` … `harness ask send`），再用 `--ask <id>` 重新记录阻塞；旧的 `task block --reason --need` 仍能记录，只是停止会被拦住。
- **Codex 现在能收到会话简报了。** Codex 把以 `[` 开头的 hook 输出当作 JSON，读不懂就丢掉，也不提示；而 harness 的简报和消息提示都以 `[harness]` 开头，以前从没送到模型那里（#196）。
- **改动另一台机器要先预演，连接中断不算有结果（#197）。** 通过 `ssh` 的命令需要询问时，问人之前要写明目标主机、预演记录
  （没法预演要说明原因）和回滚方法。只是查看不会问。连接中断时结果未知，核对过那台主机之前，这项改动不会再执行
  （→ [在另一台机器上](docs/authorization.zh-CN.md#在另一台机器上)）。
- **停止闸门在 dsh 里不再无限拒绝（#197）。** dsh 把拒绝的文字当成提示发回来，计数因此重新开始。在 dsh `0.3.0-rc.5` 的会话里，
  两道闸门都用脚本模型触发过；级别保持 `contract`（→ [dsh](docs/integrations.zh-CN.md#dsh--contract)）。

- **封网期暂停长期授权，提示写明原因和结束时间（Refs #238）。** 项目在 `.harness/project.toml` 里声明 `[[freeze]]` 窗口（`from`、`until`，可选 `timezone`、`reason`、`mode = "ask" | "deny"`、`scenarios`、`targets`）。窗口内命中的长期授权保留但不生效，结束后立刻恢复，不需要重新积累。`ask` 会重新询问并写明原因和结束时间；紧急放行用 `--note "<理由>"` 批准，只生效一次，不会变成长期授权。`deny` 直接禁止。删除或放松已接受的窗口按削弱契约处理，会先询问（→ [授权](docs/authorization.zh-CN.md#封网期)、[配置](docs/configuration.zh-CN.md)）。
- **证据有了写明上限，也能脱敏后复制到本机之外（#181）。** 点名的产物超过 64 MB 或单次运行超过 256 MB 时，不再保留，而是连同原因记入 `artifacts_not_kept`；`meta.json` 读不出来或已封存记录的目录不见了的记录，`harness evidence show` 报告为被改过，`harness dod check` 和 `harness done` 拒绝。在 `engineer.toml` 设 `[mirror] target`（`dir:/路径` 或一条 shell 命令），每条写完的记录会脱敏后复制出去：私钥、常见 API 令牌和中国大陆手机号、身份证号会被替换，`MIRROR.json` 把发出的文件与 SHA-256 绑定并带上原始封印。发送失败不影响本地记录，只进入队列，用 `harness evidence mirror --flush` 重试；`harness evidence mirror --verify` 核对恢复后的本地副本。脱敏只覆盖这些形状，不覆盖任意个人数据（→ [概念](docs/concepts.zh-CN.md#证据)）。

## [0.2.11] - 2026-12-26

- **`harness loopx status` 在真实的 LoopX 上可用了，并支持 2.4.x。** 它原来运行 `loopx todo show`，而 LoopX 没有这个命令，所以总是失败；现在用 `loopx todo list --todo-id` 读取，仍然只读，目标里没有这个 todo 时会直说。在 2.4.0 和 2.4.5 上跑过之后，`harness loopx version-ok` 接受 2.4.x。新增测试把桥的参数限定在 LoopX 真有的命令之内。文档写明一个限制：持有认领的 Agent 可以换掉 todo 的验证命令再关闭它，所以以 `harness dod check` 的回答为准（→ [集成](docs/integrations.zh-CN.md#loopx--bridge)）。
- **测试 playbook 现在讲了怎么读一个偶发失败的测试。** 第 6 步本来就要求并发测试跑十次、一次失败即为缺陷，却没讲结果长什么样。
  一个比率是竞态，而每次都失败——或只在你自己的启动器下失败——那是测量工具本身：一个脱离的启动器，或者几个并行副本写检出里同一个
  固定路径，清理它们比找到一个真竞态还费时。来自一整天的压力扫描，其中三个脏结果出自测量工具，两个出自产品。
- **沉默的 upkeep 简报现在会说出它当时掌握的东西。** 在负载下跑 100 次，
  `an_old_lockfile_is_named_with_its_commit_and_the_ones_nobody_keeps_are_not` 失败了 16 次，而失败信息只有
  `a line` 一句；`upkeep::brief_line` 有不止一条路可以什么都不说，却不会说出走的是哪一条：那次查看只给 git
  300 毫秒，超时就保持沉默，而状态写入失败同样会让这一行消失——这是有意为之，且不留痕迹
  （`line.filter(|_| looked.is_ok())`）。断言本身没有放宽：简报仍必须在那一刻、第一次询问时就点出这个锁文件。
  变的是失败时会打印出它为这个检出保存的状态，以及有耐心的 `harness upkeep` 在同一时刻看到了什么，这能区分
  「查看了却什么也没找到」和「状态根本写不进去」。那 16 次失败**没有**得到解释：对原始测试在同样负载下跑 100 次，
  记录 `brief_line` 返回的每一个 `None`，没有记录到任何一次超时；随后在新容器里该测试 100 次全过（Refs #371）。
- **taste 回放写明了它的结果目录为什么是就地覆盖、从不清空。** `experiments/taste/judge/replay.sh`
  重新生成到一个固定路径，而 `the_taste_judge_tests_hold` 正从同一个测试程序的另一个线程读它。`arena.write_json`
  在重写过程中保持每个文件完整（mkstemp 加 rename），其后一步又让两次生成的内容完全一致，所以那个读者分辨不出
  自己读到的是哪一次。为了整洁在那里加一个 `rm -rf`，会把一次无害的重叠变成 `make verify` 在负载下的偶发失败。
  仅注释。
- **发布不再等待 Apple 芯片的构建机器。** GitHub 没有可分配的机器，v0.2.10 因此两次没能发出。发布流水线现在用 Intel
  macOS 机器构建这个安装包，并检查它的架构和签名。发布前不再试启动它，因为 Intel Mac 运行不了。
- **清理检查现在问的是清理所承诺的事。** 上一处修复让
  `note_agent_remembers_the_runner_once_and_prunes_the_dead` 去问「不留下没有数字 `pid` 的条目」，这能抓住埋下的垃圾条目，
  却比 `note_agent` 自己的 `retain` 弱：后者只保留 `pid` 读得出数字**并且** `lineage::alive` 为真的条目，所以一个 `pid`
  是数字但进程已死的条目能通过这条检查。现在它与 retain 一致。两个方向都验过——在这样的条目从清理中存活下来的状态下，
  先前那条检查通过，这一条失败。
- **一条测试声称「垃圾条目随清理一起出局」，而它根本无从察觉条目是否还在。**
  `note_agent_remembers_the_runner_once_and_prunes_the_dead` 里的检查写的是 `all(Value::is_object)`，可它埋下的垃圾条目
  `{"not-an-object": true}` 本身就是一个对象，所以无论清理有没有把它丢掉，这条断言都通过。`note_agent` 只保留 `pid` 读得出
  活进程号的条目，而这正是该条目缺的东西，于是检查改问这件事：不留下任何没有数字 `pid` 的条目。两个方向都验过——在垃圾条目
  存活的状态下，旧检查通过，新检查带着它一直写着的那句消息失败。
- **通过的安装器测试不再打印 `fatal:`。** `tests/installer.sh` 会建一个临时远端，把当前检出推进去；如果这次运行自己的 git 配置打开了 push negotiation，
  这个探测在还没有任何引用的远端上会失败，git 就先打印 ``fatal: expected 'acknowledgments', received 'packfile'``，然后退回普通方式照常推送。
  推送一直是成功的，代价是一个通过的测试旁边出现了那个词——下一个排查真实安装器故障的人正是搜它。现在这条推送加了 `-c push.negotiate=false`，
  这是 git 2.43 认识的写法：`--no-use-push-negotiation` 在那个版本里不是一个选项。

- **检查项可以对环境动手，并撤销自己做过的事（Refs #316）。** 项目检查项接受 `claim = [...]`（全部认领或一个都不占：三台设备只认领到两台就都退回）、`prepare = { key = value }` 和 `act = { ... }`，都经由它的提供方。所有操作一次性请示授权，不在键盘前提问，全部批准后才用掉批准；运行之后无论通过、失败还是根本没跑，一切都撤销、退回，撤销不了的留在任务台账上挡住任务关闭。`harness testbed claim` 和 `unclaim` 可以一次处理多个资源，要么全成要么全不做。改动 `claim`、`prepare` 或 `act` 算放宽契约。

- **先解析（Refs #316）。** `harness task new` 在开工前就读出每个项目检查项对环境的要求，对提供方回答的每个 `needs_human` 起草请示，缺账号这类事第一分钟就问出来；`harness testbed resolve` 可以再读一遍。提供方的 `needs_human` 按协议是一种拒绝，过去被当成读取失败报告而没有起草请示，现在会起草。

- **为组织一次性登记提供方（Refs #316）。** `engineer.toml` 里的 `[org] providers` 指定一个清单目录，默认是组织运维目录旁边的 `providers/`；仓库或工程师的同名清单决定提供方怎么运行，但组织规定的场景压过它，`harness testbed list` 会写明。`on` 和 `read` 与规格走同一条路径：`command_on` 已删除，相等约束不满足时两者都会写明值是怎么读出来的。

- **k8s 泳道桥接器对真实 API Server 达到 L3（Refs #316）。** `harness testbed conform` 通过 `kubectl` 对 etcd v3.7.5 上的 kube-apiserver 和 kube-controller-manager v1.38.0 跑过它，没有节点（由 [k8s-real.sh](rust/tests/fixtures/testbed/k8s-real.sh) 搭建）；那个服务器拒绝的两种写入——对 `device/1` 这类资源的认领、超过 63 个字符的任务 id——现在都能用了，`code.<repo>` 的 `prepare` 和 `compensate` 会在时限内等发布完成。
- **compose 桥接器（Refs #316）。** `harness testbed serve compose` 是 k8s 泳道桥接器在笔记本上的对应物：一个实例就是一个 docker compose 项目，归属任务记在其服务的标签 `harness.dev/task` 上。它从标签 `harness.dev/commit` 或镜像标签读 `code.<repo>`，停掉的服务读作 `not running`，`config.<service>.<VAR>` 只按完整键名读，版本号都是容器 id 加启动时间。`prepare` 写一个 override 文件并运行 `docker compose up -d --no-deps`，撤销副作用任何进程都能补偿；写入和认领（带防护令牌）都先拿 `.harness-compose/` 下的锁目录，笔记本上两个会话同时写，总有一个拿到 `conflict`。守护进程不应答是 `unavailable`，用户打不开套接字是 `needs_human`。只对 docker 快照文件（`--snapshot`）跑过，在那里达到 L3；没有接过 docker 守护进程。

- **把分支条目重放到 main 的列表上时，不再丢掉条目的续行。** 十二条分支经同一处 `[Unreleased]` 冲突落地时，取分支自己的条目是按首行取的，于是唯一一条写成多行的条目（#235 的）只带着开头半句进了 main。那十二行已补回；错在判据的主语是「条目的首行」而不是「条目」。

- **测试 playbook 点名了「会因错误原因失败」的那类检查。** 一个复述了自己并不拥有的值的测试——从它所守护的文件里抄来的默认值、从配置里抄来的字面量——能通过反向探针，然后在有人出于正当理由改动那个值的那天变红，并把账算到代码头上。`harness playbook testing` 现在会问：如果有人合法地改了这个测试点名的值，它会不会为错误的原因变红；并把「复述借来的值」与「断言 mock 自己的输出」并列为反模式。

### Added

- **按需回收闲置的 Cargo 依赖。** 仅清理超过 24 小时的 debug 注册表依赖库，保留程序和工作区源码。检测到占用或状态不明时跳过。

- **拿当初的预期和后来的结果对照。** `harness bet add` 写下一个选择、放弃了什么、选对了会看到什么、哪天回来看，写下后不能改。到了那天，简报用一行提醒；`harness bet settle` 把结果放到预期旁边，说「成立」需要一次运行或人的话。新写一条或新建相近的任务时，会带出以前的结果。不打分，也不强制。`harness playbook judgement` 从「该不该做」问起（→ [基本功](docs/fundamentals.zh-CN.md#判断力)）。
- **日常工作的每个岔口都有一个问题，按你的层级来问。** `harness judge` 在开工前问值不值得做、最多花多少、谁来定；途中问选哪条路、怎么测、要不要继续。每个问题下面列出已有的几条事实，并写明出处。`harness judge take` 把回答记在任务旁边：Agent 的是建议，人的为准；两者不同时，下次做相近的工作会带出来。给预算加上 `--stop-at`，过了这个点会话简报会提醒一次，该重新想一想了。标题没对上场景时，用 `--scene` 自己选。不打分，没有回答也不会拦着你（→ [基本功](docs/fundamentals.zh-CN.md#判断力)）。
- **层级到 P10 了，`company`（`4-1`）：** 一家公司多年的技术方向。P9 要做到的，P10 也要；`harness growth --gaps` 会拿 P9 的记录与它对照；`cio` 岗位现在负责到这一层。没有这一层的旧记录和 `[org.ladder]` 配置照常可用（→ [层级](docs/org-layers.zh-CN.md)）。
- **留到以后的事，到时候会回来（#191）。** 不带内容的 `harness task debt` 列出这里欠下的事、什么时候到期、在代码的哪里。`--when` 写一条命令，通过就提前到期；`--owner` 写谁来还。延期要写 `--why`，第二次起要有人的话。有提交去掉标记才能关闭，只在工作区删掉不算。新增的 `TODO(T-…)` 必须写明你的未完成任务。任务关闭之后才到期的豁免，看板也会留下后续任务（→ [基本功](docs/fundamentals.zh-CN.md#留到以后的事)）。

- **报告按你指定的读者来判（#192）。** `engineer.toml` 的 `[report]` 里用 `audience` 写平时的读者；`harness task new --for` 或
  `harness task edit --for` 为一个任务另行指定，消息第一行写 `For: quality` 只管这一条。停止检查和 `harness report lint` 按这位读者的篇幅判，
  指出缺了他需要的什么，并写明读者是谁。`harness report --for lead,quality` 从同一份记录开始写多个版本，一起检查时会比对数字、未完成项和引用的运行。
  没有指定读者时，停止检查和原来一样（→ [概念](docs/concepts.zh-CN.md#报告)）。

## [0.2.10] - 2026-12-25

- **任务包默认不带原始日志，导出前检查敏感内容（#235）。** `harness task export` 现在先列出将带走的每个文件及大小。原始 `output.log` 默认**不**携带，需要 `--with-logs`：每条证据记录仍带命令、退出码、提交以及日志的 SHA-256 与字节数；导入不带日志的任务包时，记录写为「原文未附带」、不算已核对（`harness evidence show` 显示 `raw output not carried`）。写入前，导出会读取任务记录、交接、请示，以及将带走的每条证据记录（其 `meta.json` 与日志，含解码后的 base64 片段），检查常见敏感内容——中国大陆手机号、18 位身份证号、PEM 私钥、已知前缀的密钥（`AKIA…`、`sk-…`、`sk_live_…`、`ghp_…`、`xox…-…`、`AIza…`、JWT）与高熵 token——命中即拒绝（退出码 1），只指出类型、位置与 finding 编号，绝不回显内容。人在自己的终端可用 `--allow-sensitive S-…` 按编号逐项放行，放行记入任务包；Agent 会话不能做这个决定。没有新字段的旧任务包仍能导入并通过校验（→ [检查能找到与找不到什么](docs/cli.zh-CN.md#配方)）。**如果你依赖旧行为：** 默认导出不再携带 `output.log`，要像以前一样带上请加 `--with-logs`。

- **桥接器编写指南，附一个达到 L3 的模板（Refs #316）。** [docs/bridge-guide.zh-CN.md](docs/bridge-guide.zh-CN.md) 带企业团队走完全程：把系统映射到模型、如实读取、不加锁的写入、带防护令牌的认领、任何进程都能执行的撤销、用对拒绝错误码，直到发布清单并在 CI 里验收桥接器。模板 `examples/testbed-config-centre` 是一个用 POSIX sh 写的配置中心桥接器，只通过五个待替换的函数访问系统；有测试对它运行一致性测试套件。
- **测试环境提供方协议成文（Refs #316）。** [docs/testbed-protocol.zh-CN.md](docs/testbed-protocol.zh-CN.md) 是企业编写自己桥接器所依据的契约：传输、清单、每个字段、各个操作、事实与版本号、不加锁的并发、封闭的错误码列表、安全和版本规则。JSON Schema 编进了二进制（`harness testbed schema request|response|manifest`），并有测试把它和代码对齐。请求现在带 `id` 和 `actor`，拒绝带 `code`，清单带 `protocol`。违反规则的响应会被 harness 拒收；一致性测试套件的 L1 现在还检查：未知操作和协议 2 以 `unsupported` 拒绝，不认识的字段被忽略。
- **k8s 泳道桥接器（Refs #316）。** `harness testbed serve k8s-lane` 是以 Kubernetes 命名空间为泳道的提供方（`harness.dev/lane`、`harness.dev/task`）：它读的是从任务泳道发出的请求实际打到哪里——泳道里的 Deployment，没有就是基线的——发布没完成的会单独标出；写入只通过先测 `resourceVersion` 的 JSON Patch，由 API Server 在任意机器上的写入方之间裁决。`bound = "task"` 现在绑定工作区里任务改过的每个仓库，接受七位及以上的缩写提交，未提交的改动永远对不上。清单的 `command` 可以带参数，其中的 `harness` 就是调用它的那个二进制。只对集群快照文件（`--cluster`）跑过，没有接过真实集群。
- **可验证环境第一版（Refs #316）。** 项目的 `[[dod.item]]` 可以带 `[dod.item.env]`：按事实写约束（`equals`、`one_of`、`at_least_version`、`bound = "task"`、带新鲜度的 `at_least`、`isolate = "task"`、`claim = true`、`within_s` 加 `until`），由 `read` 命令和 `provider` 读出。提供方是在 `.harness/providers/<名字>.toml` 里声明、通过标准输入输出说带版本 JSON 协议的可执行文件。运行前先读取并核对事实，不符就不运行；不加任何锁：运行后再读一次，运行期间有值变了，这次运行作废。`one_of` 每格跑一次。观测窗口通过提供方读取，"还没生效"和"失败"分开。规格、指纹、校验和窗口都封印进证据。`harness testbed` 能列出提供方、识别实例、跑一致性测试（L0–L4），并在授权下认领、操作和补偿；有未撤销的副作用或未退回的认领，任务不能关闭。改 `env` 或 `provider` 要等人同意。用本地命令和一个模拟提供方测试过，还没有接过真实的泳道、配置中心、设备农场或供应商沙箱（→ [H8](docs/requirements/H8-verifiable-environments.zh-CN.md)）。

- **确定性检查被合并运行，并学习其耗时（#105）。** 验证缓存键现在还覆盖声明的工具链、文件和环境输入（`.harness/project.toml` 里的 `[[gates.input]]`），以及每个 git 子模块的 HEAD 与工作树脏状态；输入变化或无法回答会强制未命中，不声明任何输入的项目保持原有的键、回执和输出。同一检出里两个进程同时运行同一检查时共享一次执行——第二个加入运行并复用证据；失败或中途死亡的产出者会被等待者接管，绝不会变成通过。标为 `live = true` 的检查（`[[dod.item]]` 或 `[[gates.part]]`）从不缓存、不合并，每次都运行。每个键最近 50 个完成耗时给出最近秩 p95（少于 20 个样本为未知，从不是 0）；每次缓存命中或加入复用都计为一次避免的执行，显示在缓存行上，并可用 `harness resource costs [--json]` 查看。**如果你依赖旧行为：** `harness resource costs` 是新命令；声明了 `[[gates.input]]`、含子模块或 `live = true` 的项目会看到新的未命中与详情后缀；把已接受的 `live = true` 项改成关闭会先问人（→ [主机资源管理](docs/host-resources.zh-CN.md#使用-p2-1合并确定性检查并学习命令耗时)）。

- **本仓自身的并行交付实测（Refs #9 #14）。** 用 git 与 GitHub API 复盘两轮并行会话的 13 次合格交付：每次交付的

- **采用判定现在会说清是哪一种证据库撑住的（Refs #19 #21）。** 上一轮那道「判定必须有留存运行支撑」的闸门，是可以在

- **场景规则包：SaaS、国内云、客户现场和硬件（Refs #233）。** 二进制自带四个可读 TOML 规则包（`rust/data/packs/`），共 26 条普通 `[[auth.rule]]`，每条都带官方文档备注和至少一条应询问、一条应放行的样例（`samples.json`）：`saas`（Vercel、Wrangler、Supabase、Stripe live、Netlify、Firebase、Fly、Heroku）、`cn-cloud`（`aliyun` 删除/停机、`odpscmd` 破坏性 SQL、`ossutil rm/rb`、`lark-cli im`）、`on-site`（`scp`/`rsync` 把数据文件拷到另一台主机、`psql`/`mysql`/`sqlcmd` 对非 localhost 的破坏性 SQL）和 `hardware`（`espefuse.py burn_efuse`、`esptool.py erase_flash`、`fastboot flashing lock|unlock`、`nrfjprog --eraseall`、AWS IoT 作业与注册表删除）。不可恢复的硬件动作是红线（`data-loss` 场景里 `level = "red"`）：每次询问、需要先写计划、不产生长期授权、拒绝 `always`。`harness init` 和 `harness doctor` 按仓库文件与依赖推荐包、不自动启用；由人用 `harness auth packs apply <name>` 启用（Agent 会话被拒绝，退出码 4），`harness auth packs list|show` 只读。`experiments/scn-02/` 离线回放用真实二进制跑 159 条样例：47 条询问、55 条放行、57 条开发/只读 0 误拦（→ [场景规则包](docs/auth-packs.zh-CN.md)）。

- **把重任务路由到远程 Linux worker 的模型（#106）。** 离线模拟器（`experiments/host-106/`）与纯策略函数（`rust/src/remote_route.rs`，未接命令或 I/O）：显式数据边界（密钥留在本地，除非对该确切路径和内容摘要单独授权）、平台兼容矩阵、两端校验的传输清单、字节/秒/请求会话上限且超限回退本地、结果溯源与启用路由前的等价输出证明。23 个合成用例中 6 个可路由任务端到端 15.9 s，本地 51.7 s；全部输出与本地一致（→ [多工作区主机资源](docs/host-resources.zh-CN.md#远程-linux-worker106)）。

- **实验：把误放和误拒归因到验证器规则版本（Refs #157）。** `experiments/ver-01/` 是一个离线、只用 Python 标准库的实验：独立裁决（只读适配 `experiments/idv/` 已提交记录）、用户纠正和生产反馈被关联到原验收项、验证器规则版本和证据，按「验收项 + 版本 + 内容摘要」去重，并归为 `false_accept`（误放）、`false_reject`（误拒）、`missing_evidence`（缺证）、`requirement_change`（需求变更）或 `unknown`（未知）。只有前两类计作验证器错误：缺证与需求变更进入错误率分母但不进分子，`unknown` 与未归因反馈两者都不进。每个规则版本输出带明确分子/分母的错误率、误放率/误拒率、复验一致率、成本和人工升级率；分母为 0 或没有记录的字段为 `null` 并列出未知项 ID，绝不为零；每条裁决保留判定依据。四类各有一个自包含复现案例，重放得到同一类别和规则。20 个固定种子的确定性合成反馈流覆盖四类与重复：默认种子 1 共 25 条原始反馈，去重后 17 条（验证器错误 6、非错误 8、未知 3）；IDV 只读适配 0 条反馈，错误率为 `null`、复验一致率 12/12。全部是合成数据，不是真实规则版本的实测。测试：`experiments/ver-01/tests/test_ver01.py`（68 项）与 `rust/tests/ver_01.rs`；复跑：`sh experiments/ver-01/replay.sh`（→ [ver-01](experiments/ver-01/README.md)）。

- **RSI-000 的记录要对得上它自己（Refs #15）。** 两个测试直接读 Day 0 实验的目录：里面的每个文件都必须在报告里被点到名，

- **发布说明里混进来的变更日志条目能被抓住（Refs #343）。** v0.2.9 定版时，一个跨着这次发布还开着的分支把自己那条未发布的条目合并进了带日期的小节，

### Added

- **一轮实验可以指名它的对照要跑哪个工程师（Refs #22）。** RSI-005 的 compare 步骤过去只会跑那个离线替身：计划模板直接写死了它的
  runner，连同 0.05 USD 和 60 秒的上限，所以真实工程师根本没有入口。现在一轮的 `compare` 块可以指名 `cli`、`model`、
  `budget_usd` 和 `timeout_s`，默认值就是模板原来的值；模板本身一字未改，RSI-015 当作冻结物读的那份哈希照旧。
  若上限覆盖不了本仓库已经量到的运行——0.1262944 USD、313.5 秒，出自
  `experiments/rsi-002/results/report.json` 的六次运行——则在调用 runner 之前就拒绝，而不是把每一次运行都掐死、换来零个对照。
- **读取 MCP 服务器的测试接入 CI，用固定版本的 MCP SDK 运行，并写明它的能力和限制（Refs #273）。** CI 新增两个作业：`mcp` 构建二进制，从 `integrations/chatgpt/requirements-test.txt` 在一次性虚拟环境里安装 `mcp==1.30.0`，并用临时的 `HOME` 和 `HARNESS_HOME` 运行 `integrations/chatgpt/test_mcp.py`；`codex-plugin` 安装 `@openai/codex@0.177.4` 并在一次性主目录里运行 `integrations/chatgpt/test_install.py`。支持的 MCP SDK 范围是 `>=1.21.1,<2`（`integrations/chatgpt/mcp_compat.py`）；`test_mcp.py` 在导入 SDK 之前先检查版本，版本不符时打印已安装版本、支持范围和安装命令并以 2 退出。`test_mcp_version.py` 和 `rust/tests/mcp_compat.rs` 覆盖版本范围、提示信息和固定版本。企业研发栈与集成文档（中英文）写明读取服务器提供什么、不能做什么；已验证的版本和手动步骤见 `integrations/chatgpt/TESTING.md`。（→ [集成](docs/integrations.zh-CN.md#本地-mcp-服务器a4)）
- **一份操作目录，包括组织的（#184）。** `engineer.toml` 的 `[org] tools` 指向组织分发的文件，其中的操作和你的、项目的一起列在 `harness tools` 里。条目可以写明怎么预演（`harness x --dry-run <名称>`）、由哪个操作撤销；没有退路的发布会被指出。审批要求累加，仓库不能取消组织的要求。**如果你依赖旧行为：** 带 `scenario` 的操作，直接输入它的命令现在也会询问；命令本身已知的风险（例如发布），`harness x` 也会另外询问（→ [配置](docs/configuration.zh-CN.md#projecttoml)）。
- **再加九个回放种子，并测出隐藏验收可以断言什么（#16）。** 回放种子目录现在是 19 个问题组共 20 个种子（本轮加九个）：又从本仓库的合并历史里筛了十个候选，九个成为种子，第十个被筛除——它的检查需要一个已接受的项目契约，而接受只能由人在自己的终端里做。每个验收都在参考元数据里标明它测的是行为（退出码、文件字节、写下来的 id 或结构）还是它所处的环境（一句话、一个预算、一个路径）：八个测行为，一个同时测机器。"测环境的验收更容易坏"这个说法，用五个种子的"仅凭措辞"孪生脚本做了对照检验，在与 `main` 的这个距离上并不成立（→ [`rsi/README.md`](rsi/README.md#round-3-2026-12-25-nine-more-seeds-and-what-an-acceptance-may-measure)）。
- **Worker 记录会说交付物来自哪个工作区，并带上它所指名证据的印章（Refs #29）。** 两处各把原本混为一谈的状态拆开：交付物记下
  `workspace`（`<机器>:<标记>`，标记取自仓库自己的首个根提交；没有任何东西可资区分那棵树时为 `unmarked`），每个证据 id 在
  `evidence_store` 旁记下 `evidence_seal`——那个库当时在这条留存记录上盖的印章，只在 harness 自己在那里读过该记录、且该库的印章链
  当时为它背书时才写。`harness worker check` 现在为每个交付物报告三种工作区状态——就在本机、在别处、或者同名路径下是**另一棵树**
  （算问题）——并且只在工作区确实在本机时才去磁盘上读那个文件，于是留在另一台机器上的工作区不再被说成「文件缺失」。在读不到那个库的地方
  读到的证明会说明它当初被记录时是经过核对的；被带到本机的证明会与它的印章对照，而不是印章所覆盖的那份记录的副本会被拒绝，不会被当真。
  印章是那个库自己的——它说的是这份记录自封存以来没有被改动，而不是它当初写下的内容为真——`worker check` 会把这一点与状态一起打印。
  退出码不变；`--json` 新增 `workspace[]` 与 `proof[].seal`（→ [worker 记录](docs/worker-record.zh-CN.md)）。
- **发生了什么，哪个原因得到了证明（#188）。** `harness timeline` 把提交、有记录的运行、事件，以及你导入的部署、配置或日志文件放到同一个时钟下，每条都带来源。没人记录的时段写 `no data`；时间没写时区的文件会被拒绝。`harness hypothesis` 记录可能的原因：只有两次运行，一次有这个原因、一次没有，才能证实。`harness report lint` 和完成标准会拒绝引用其他内容的根因。**处理事故时：** 交接里的 `## Root cause` 现在必须引用已证实的假设，或写明 `Unknown:`；`[dod] disable = ["cause"]` 可关闭（→ [概念](docs/concepts.zh-CN.md#发生了什么为什么)）。
- **新版本先在一台机器上试。** 写上 `[update] after = "@ada"` 的机器，要等 ada 那边的人认可才装新版本。`harness self trial` 按各自关闭的任务对比新旧版本，`harness self vouch` 让其他机器装上，收回时它们会得到提醒（→ [自动升级](docs/updates.zh-CN.md#先在一台机器上试)）。
- **skill 能传到别的机器，由那边的人同意后才安装。** `harness skill share pdf --to @bob` 传出你 Agent 工具里的 skill。那边用 `harness skill show` 看到全部内容、哪些文件是程序、它要求什么；`harness skill accept` 安装的就是看到的那份，内容变了要重新同意（→ [概念](docs/concepts.zh-CN.md#传到另一台机器)）。
- **高风险改动只有单元测试不算完成（#189）。** 给检查项写上测试级别 `level`，给 `[risk.high]` 写上最低级别：新增查询却只有单元测试，任务就不能完成，并会指出缺 `integration`。要跳过，须由你写明理由豁免。`harness init` 把脚本里找到的级别起草成注释，并列出缺失的。没写级别的项目，检查方式不变（→ [概念](docs/concepts.zh-CN.md#项目)）。
- **你给的日期守不守得住，只给你自己看。** `harness estimate` 把每个已完成任务的第一个日期和关闭时间对比：中位数和中间一半的范围、差得最远的任务及其记录、延期是不是在到期前就有记录。不足 5 个任务时不给典型值。之前的计划明显超时，新定日期时会多一行提示，但不改任何东西。方法见 `harness playbook estimating`（→ [工程基本功](docs/fundamentals.zh-CN.md#守得住的日期)）。
- **没人提但已到期的事，现在看得到。** `harness upkeep` 列出 90 天没有提交动过的锁文件、在同一个提交上既通过又失败的检查，以及项目在 `[[upkeep]]` 里声明的事：有周期和命令的演练，或证书到期这样的日期。每行都有依据和建任务的命令；它不执行也不建任务，演练只能由一次通过的运行来了结。会话简报最多说一行，同一件事一个月内不重复。修改或删除已声明的项要先问人（→ [日常维护](docs/fundamentals.zh-CN.md#日常维护)）。
- **接手没人说得清的系统。** `harness takeover [path]` 用一页写明一个系统或目录怎么运行和验证、上次什么时候通过、从哪里开始读、有哪些相关记录、可以问谁。没有找到的内容逐条列成问题，并给出一行可以建成任务的命令。它不写入任何东西。方法见 `harness playbook takeover`（→ [工程基本功](docs/fundamentals.zh-CN.md#接手一个系统)）。
- **别人的改动，一页看清。** `harness review <分支>` 列出评审的人先要知道的事：出错时不是退回就能了事的文件、改了或少了的测试、反复修的文件、作者的说法、harness 没看到的，以及这些事实引出的问题。它只读 git，不运行任何东西，也不下结论。加 `-t <任务>` 还会列出任务的记录和怎么签；谁能签没有变。`harness playbook review` 讲怎么读改动和设计、怎么写意见（→ [基本功](docs/fundamentals.zh-CN.md#读别人的改动)）。
- **可读性和性能结论，用你已有的工具来检查（#190）。** 配置了却没人运行的 linter，`harness init` 和 `harness doctor` 会点名，`harness bootstrap --linters` 起草检查项。`[risk.high]` 里的改动要由另一个会话读过。承诺变快的任务要满足 `measured`：改动前后各跑一次同一个基准，或在交接里写 `## Measurements`。**觉得太多：**`[dod] disable = ["measured"]`（→ [基本功](docs/fundamentals.zh-CN.md#性能结论)）。
- **`harness comments scan --changed` 只看任务新增的注释。** 扫描把整条注释和下面的代码比较；`harness comments apply` 不再把一条注释删掉一半，也不再删除字符串里的行。大约每八条仍有一条判断错误，所以默认不作为检查项，由你决定是否放进去。

### Fixed

- 别人写的文字（例如 `harness timeline` 里的提交标题）可能把控制字符带进你的终端；凡是 harness 按单行打印的地方，现在都会去掉。
- `harness growth --days` 给特别大的数不再崩溃。
- 已结束的 lane 有时会多留一小时工作目录，或让 `harness lane drop` 被拒绝，原因是它自己的进程还站在里面。

### Fixed

- **`harness handoff --check` 拒绝任何绝对路径的链接目标，以及任何跳出工作区的链接（#269）。** 以 `/` 开头的 Markdown 链接目标不管根目录是哪个都拒绝；相对目标先按任务根目录解析、跟随 `../` 和符号链接再判断，所以 `/data/shared/x.txt` 和指向 `../outside.md` 的链接不再通过。正文的根目录名单加长，新增 `/data`、`/srv`、`/etc`、`/usr`、`/workspace` 和网络共享，而 `/api/orders` 这类路由仍然通过（→ [概念](docs/concepts.zh-CN.md#交接)，[A7](docs/requirements/A7-portable-references.zh-CN.md)）。

## [0.2.9] - 2026-12-25

### Added

- **OTA 与 IM 验证环境的需求页（Refs #316）。** H8 列出这两类产品难以验证的原因（预言机在供应商、数据是活的、真实订单不可逆、泳道里的十个服务、多方多端、旧客户端、外部推送、规模），并给每一条写明由环境的哪个维度回答、桥接哪个系统、怎么证明运行打到了目标。方案提出：提供方是说带版本 JSON 协议的可执行文件；先按任务隔离、再乐观校验，不加锁（其他机器上的开发者看不见本机锁）；指纹封印进记录。只有这一页，目标方案还没有实现（→ [H8](docs/requirements/H8-verifiable-environments.zh-CN.md)）。
- **新增 7 个回放种子，并留出一个独立问题（Refs #16 #21）。** `rsi/` 现有 11 个种子、10 个问题分组：从本仓库自身的合并历史中筛选
  10 个候选修复，7 个成为种子（探索：`integrate-symlink-tracked`、`doctor-broken-cli-not-wired`、`brief-closing-line-room`、
  `zcode-process-hook-argv`、`hooks-unadopted-directory-quiet`、`triage-task-needs-its-task`；留出：
  `doctor-disabled-hooks-not-wired`），每个都经 `harness rsi seeds --verify` 验证旧版失败、修复通过。被淘汰的 3 个在
  `rsi/gaps.json` 中记录原因。留出折现在包含一个独立问题，而不只是探索种子的变体，复验端轮换因此能换掉隐藏种子；留出**变体**仍要求
  同一问题在探索中有种子。`harness rsi seeds --report` 以问题数报告样本规模，并说明有多少留出问题独立于探索
  （→ [回放种子](rsi/README.md)）。
- **Android app 预览版，需从源码构建。** `apps/android` 在手机上显示桌面 app 的内容，也能批准一次或拒绝。它直接连桌面 app，
  没有服务器，不需要账号，扫码配对。运行 `harness auth channel phone` 之后才有按钮，批准时要通过手机的锁屏验证。只在模拟器里
  运行过，没有在真手机上运行（→ [Android app](docs/android.zh-CN.md)）。
- **Claude Code 或 Codex 会话自己把用量结算进轮次（Refs #17）。** 用 `HARNESS_ROUND=<轮次>` 和 `HARNESS_ROUND_POOL=<rsi|seller|org>` 启动：每轮在提交提示时预留——轮次容纳不下就拒绝——每次模型调用按模型和 token 结算，数据来自 Claude Code 写的转录，或来自 Codex 的 `PostModelRequest` hook（第七个 hook，由 `harness integrate codex` 接线），在每次请求结束时结算。任务 Agent 的调用计入派生它的那个会话的轮次，并标明是哪个 Agent 发起的：只算一次，绝不和父会话重复计算。读不到的用量结算为未知，绝不为零；同一用量出现两次只计费一次。用按每个工具真实记录形状写的 fixture 测试，没有在真实会话上运行（→ [把 Agent 会话计入轮次](docs/economics.zh-CN.md#把-agent-会话计入轮次)）。
- **运行写明测的是什么，检查项可以要求它（Refs #236）。** `harness prove --on-read hw='<命令>'` 在运行前执行命令，保留它输出的第一行和命令本身；
  `--on env=staging` 保留声明的值，没有任何核实。读不出来的值会让运行不进行。`harness dod add "…" --on hw=B` 建的检查项只能由关于 `hw=B`
  的通过运行证明：A 版硬件上的通过会被拒绝，并指出它测的是什么。项目的 `[[dod.item]]` 可以写 `on = { hw = "B" }` 和
  `read = { hw = "<命令>" }`：运行 `run` 之前先读取这些值，对象不符就不启动。没写这些值的运行和检查项，磁盘上的内容不变。
- **实验：与 P1-2 合并后复测自适应准入（Refs #138）。** `experiments/host-138/` 用 4 代理、2 包、12 轮平衡基准和单 worker 对照重跑直跑、固定与自适应：Mac（14 核，Node 26；自适应 0.394 秒 vs 固定 0.471 秒、直跑 0.233 秒，9/12 胜），两台静默的 4 核 Linux VPS（Node 22；自适应 0.707/0.922 秒 vs 固定 1.155/1.669 秒、直跑 2.799/3.771 秒，各 12/12 胜），记录启动、排队、Node CPU、峰值 RSS 与一致的输出 sha256。显式 `HARNESS_RESOURCE_SLOTS`/`HARNESS_RESOURCE_JOBS` 上限同样约束自适应计划，压力叠加在其上；新增集成测试覆盖两者。
- **查看哪些操作没有询问就执行了（#183）。** 默认关闭。在 `.harness/project.toml` 写上 `[audit]` 后，授权闸门放行的每次调用都留一行：哪个程序、为哪个任务、因为什么。参数和输出可能含密钥，不写入。`harness auth audit` 按原因分组，能看出哪些程序没有规则认识。Agent 可以开启，关闭要有你的话（→ [哪些操作没有询问就执行了](docs/authorization.zh-CN.md#哪些操作没有询问就执行了)）。
- **在桌面 app 里直接批准或拒绝。** 先在你自己的终端运行一次 `harness auth channel desktop`，之后点**批准一次**或**拒绝**
  即可，不用再复制语句。红线仍要输入目标名；答复只对当时显示的请求有效；由 Agent 启动的 app 会被拒绝。默认关闭
  （→ [开启按钮](docs/desktop.zh-CN.md#开启按钮)）。
- **按名字使用凭据（#198）。** 凭据由你登记一次，写明你平时放在哪里：系统钥匙串、环境变量，或 1Password 之类的工具。你同意后，`harness secret run --use <名字> -- <命令>` 只把真值交给那一条命令，并从输出里换掉，编码后的也换。同意管多久、管多宽由项目给基准，你的话随时可以调整，Agent 只能收紧。生产凭据每次都问（→ [按名字使用凭据](docs/authorization.zh-CN.md#按名字使用凭据)）。
- **谁做过这样的事。** `harness engineer record --area payments --layer P7` 列出本机每位工程师在这个领域、这个层级及以上关闭过的任务，依据就是任务记录。不打分，也不分配。关闭任务时，现在还会记下层级、领域、harness 版本，以及工程师当时的知识量（→ [关闭记录](docs/record.zh-CN.md#谁做过这样的事)）。
- **能识别发布。** 改动里包的版本号变了，无论哪个层级都要写明怎么发、怎么退、之后谁来看。**如果你的项目发布很频繁：** 用 `[dod] disable = ["rollout"]` 可以关掉其中一条。
- **harness 不再建议层级。** 0.2.8 会根据改动的文件推断。层级是思考的角度，应该由做事的人写明（→ [工程基本功](docs/fundamentals.zh-CN.md#层级是角度不是大小)）。
- **只给你自己看的成果草稿。** `harness growth` 整理你半年做了什么：每一行都写明出处，没人记录的结果留空。`--gaps` 指出某一层级的哪类经历还没有记录，不打分。
- **Agent 推送到 `main` 的提交必须验证过。** 项目写明了 `[gates] verify` 时，提交没有按原样验证通过、契约被放松，或命令没有写明提交号，钩子都会拒绝推送到受保护分支。`harness verify --publishable` 做检查并给出要运行的命令。你的批准不再能放行未验证的推送（→ [推送到受保护分支](docs/authorization.zh-CN.md#推送到受保护分支)）。**如果你依赖旧行为：** 用 `disable = ["shared-change.protected-push"]` 关闭这项检查，询问也会一起关闭。
- **把一位工程师知道的传给别人。** `harness lesson share L-3 --to bob --run E-…` 把一位工程师学到的教训，连同证明它有效的运行，传给本机另一位工程师；由人决定。`harness lesson shared` 看那边有没有再犯，`harness lesson withdraw` 收回。记忆也一样：`harness memory share`、`shared`、`withdraw`，副本过期会指出来。`harness playbook add` 保存你自己的 playbook，和自带的放在一起；`harness playbook share` 把它传出去，并数它被打开过几次（→ [概念](docs/concepts.zh-CN.md#把知道的传给别人)）。
- **归属和架构边界有人帮着声明，也不能悄悄拿掉（#186）。** `harness bootstrap --boundaries` 从你的 CODEOWNERS 起草归属，并为你已在用的架构工具起草检查项。带 `path`、`bad`、`good` 的项目检查是一条自证的规则：先在坏样例上失败、在好样例上通过，才算数。**如果你在用 `[[owners.area]]`：** 对照表的每一格现在都要填，删除或修改区域会先问你（→ [配置](docs/configuration.zh-CN.md)）。
- **改动请求路径要写出调用链（#187）。** 改动了 `[core]` 路径下的代码，交接里就要有一张逐跳表格。完成标准会指出哪一跳有空格、哪些调用超出时限、哪几层重复重试；没有运行能证明的跳标为推断。`harness chain` 把表格画成依赖图，`harness chain --from <file.py>:<函数>` 从 Python 代码起草。**如果你的项目声明了 `[core]`：** 从下一个任务起生效，`[dod] disable = ["chain"]` 可关闭（→ [配置](docs/configuration.zh-CN.md)）。
- **一位工程师知道的，能传到别的机器。** `harness exchange join <仓库>` 加入一个你们共用的私有 git 仓库；之后用 `--to @bob` 把教训、记忆或 playbook 传到 bob 的机器，两边各跑一次 `harness exchange sync`，完成交付、更新、收回，并回报效果（→ [概念](docs/concepts.zh-CN.md#传到另一台机器)）。

### Changed

- **Worker 记录写明证据在哪，搬一次机器不再被读成丢了（#29，ORG-02）。** 记录里每个证据 id 现在都带上它是在哪个证据库里找到的
  （`evidence_store`：机器自报的名字、工程师主目录名，以及该库路径的摘要），而且只有 harness 自己查过那个库才会写。`harness worker check`
  为每个交付物与每次执行报告三种状态之一——**在此已证**（证据在本机的库中可解析）、**在别处已证**（记录指名了一个本机读不到的库，并说是哪一个）、
  **未证**（根本没有，或者就记在本机这个库里而现在不在了）——并且三种都打印出来，不让任何东西靠沉默被读成"已证"。把 worker 搬到第二台机器上继续，
  负责人、预算、交付物、未完成项与证据指针都还在；本机读不到的库既不会被叫作"缺失"，也不会被当成证明。证据库 id 不能证明什么：机器自报其名，
  它只指向该去哪里找，仅此而已（→ [在另一台机器上继续](docs/worker-record.zh-CN.md#在另一台机器上继续)）。
- **另一组织的同伴邮件不再进来（#29，ORG-02）。** worker 不再向另一组织的 worker 发请示、读取、回复它的同伴邮件，brief 里也不再出现：对它执行 `harness ask send --channel engineer` 被拒绝（退出码 4，请示仍是草稿）；另一组织留在邮箱里的邮件不列出，`harness brief` 只说扣下了几条；对它执行 `harness ask reply` 被拒绝（退出码 4）。没有 worker 记录的工程师没有组织，邮件照旧可读（→ [worker 记录](docs/worker-record.zh-CN.md#三条保证)）。
- **`harness worker use` 自己找到会话（#29）。** `HARNESS_SESSION` 为空时（例如 Agent 自己运行的命令），这一步记录该 Agent 的 session-start hook 为命令上方的 Agent 进程记下的会话。找不到时这一步不记会话并明说，绝不猜（→ [worker 记录](docs/worker-record.zh-CN.md#命令)）。
- **一次交付，两边同时记账（#29）。** `harness worker deliver` 把它的交付键在 worker 的轮次里标为有效（`harness economics reconcile` 计数的地方）；该轮次不存在时拒绝交付。无论 `worker deliver` 与 `harness economics round --effective` 谁先，一个键只标一次（→ [经济](docs/economics.zh-CN.md#轮次预算预留结算对账a3-记账)）。

### Fixed

- **基准案例不再出现内部标识。** 接口编号、两边的 schema 编号、酒店数、具体日期、测试里的内部包路径、标识规则词表里的厂商名，以及规则测试和表达手册里的真实接口编号，都换成了中性的写法。规则行为不变。仓库历史里仍保留旧文本。
- **`harness worker show` 能把它打印的未完成项读回来（#29）。** 任务没有层级时，文本视图会以 ``missing field `layer` ``
  退出码 1 失败：该视图先序列化再读回来打印，而为空时省略的字段（`layer`、`blocked`）没有默认值。`--json` 不受影响。
- **`harness rsi reverify` 遇到日期晚于本机时钟的提交不再卡住（#32）。** 它把基线树和候选树喂给 `tar` 的线程，同时也是读取 `tar` 报错的线程。归档里的日期在未来时，GNU tar 每个文件警告一次，几千条警告就把管道写满，两个进程永远互相等待。现在喂数据放在单独的线程里。由 RSI-012 第二轮发现：它的临时提交日期晚于本机时钟。
- **查看 lane 不会再让某个 lane 多花一次 Agent 运行。** `harness lane list` 和前台会话里报告 lane 的 hook 会在每个
  lane 的 worktree 里运行 `git status`，git 这时会短暂锁住那个 worktree 的 index 去更新它。worker 的 `git add` 或
  `git commit` 碰上这把锁就会失败，这一轮白做，lane 只好就同一个任务再跑一次 Agent，也就是多付一次钱。harness 只读的
  git 命令现在都不再拿这把锁，Agent 在你的工作目录里提交时也不会再因它失败。
- **lane 在你查看它的那一刻结束，不会再报成中断。** `harness lane list` 和前台会话里报告 lane 的 hook，先读 lane 的记录，
  再去找它的进程。lane 写下自己怎么结束的，就在进程退出之前，所以恰好在这两步之间结束的 lane 会读成
  `interrupted — its process is gone`，它已经记下的结果——带着 Definition of Done 还缺什么的 `not done`，或者
  `done`——就这么丢了。现在只有这一个判断，在落定之前会把记录再读一遍；其余判断仍然只看记录。进程真的一声不响走掉的
  lane，仍然是 `interrupted`。
- **盲测种子包不再把答案以 diff 的形式交出去（#16）。** `harness rsi seeds --blind` 会把一个起点正是另一个已入包任务修复提交的任务也放进同一个包，对比两个起点树就能拿到那个修复。现在这样的任务会被留下，命令行点名（包里只写数量），包的 manifest 也做泄漏检查。ZCode 回放种子的隐藏验收曾被改成跟随 main，结果在它自己的修复树上失败；现在重新检查接线本身，`--verify` 恢复 4/4。
- **`harness rsi sample` 接受相对目录。** 以前 `harness rsi sample ./dir` 会在 `git init` 失败。
- **会话简报重新保住结尾一行（#15）。** 简报后来又变长了（优先级阶梯、授权行里的审批、任务的优先级与用时），满任务的简报占满 2000 字符预算，最后一行 ``Method: … Done is `harness done`, never a sentence.`` 又是第一个被挤掉，和 RSI-000 修复前一样。现在这一行先占住自己的位置，挤不下时先去掉它上面的可选行。`[brief] max_chars` 默认改为 2400，满任务的交接、阶梯和结尾一行都放得下。**如果你依赖旧行为：** 在 `engineer.toml` 里设 `[brief] max_chars = 2000`。
- **无论 Agent 怎么写路径，你的批准记录都受保护。** 设置了 `HARNESS_HOME` 时，命令可以写入 `$HARNESS_HOME/engineers/<名字>/auth.json`，等于自己批准自己；程序里写 `~/.harness/…/secret-leases.json` 可以给自己放行凭据。现在两种都会被拒绝。
- **写在模板空白小节之后的同名交接小节现在能读到。** 以前会被当成没写。
- **`harness prove -- npm publish` 和 `npm publish` 一样会先问你。** 以前写在 `harness prove`、`harness queue run`、`harness resource run` 后面的命令没有被检查，红线操作可能不经询问就执行。

## [0.2.8] - 2026-12-24

### Added

- **harness 会自己升级到最新发布版（#200）。** 只要在用就行：后台进行，最多每小时一次，下载、校验、试运行后替换，什么都不用等。下一次会话用几行话说明改了什么。`harness self changes` 看全部，`harness self rollback` 退回，`[update] auto = false` 关闭。0.2.7 及更早的版本需要再跑一次安装脚本（→ [自动升级](docs/updates.zh-CN.md)）。**如果你依赖旧行为：** harness 以前自己不发网络请求；现在安装好的发布版会向 GitHub 询问最新版本。
- **凭据、权限和共享环境的改动会先问你。** 新增两类场景。`access` 是红线：云端角色和密钥，仓库的密钥、成员和分支保护，生产集群的密钥和角色。`shared-change` 包括写入生产集群或主机、`terraform apply` 一类命令、指向生产的部署脚本、推送镜像、合并 PR，以及直接推送受保护分支；对同一目标批准三次后自动放行，PR 编号或镜像标签不同也算同一目标。推送到其他所有者的仓库现在是 `publish` 红线，在远程数据库上删列或执行没有过滤条件的 `UPDATE` 归入 `data-loss`。**如果觉得问得太多：** 用 `disable = ["shared-change.image-push"]` 关掉单条规则。
- **用 `[environments]` 写明哪些是生产环境。** harness 只读取名字（`--context`、命名空间、主机、当前 kubeconfig 的 context）。名字里没有 `prod` 的可以补上，有 `prod` 但不是生产的可以排除。无法判断是哪个集群的命令照常执行，由 `harness retro` 统计条数。
- **看清哪些脚本里藏着本该询问的命令。** harness 会读取 `make <目标>`、`npm run <脚本>` 和项目内的 shell 脚本会运行什么。目前只记录、不询问：`harness doctor` 列出含有这类命令的入口，`harness retro` 统计实际运行过的次数，由你决定给哪些入口加规则。
- **被改过的证据不再算通过（#181）。** 每次运行的日志、元数据和产物都会计算摘要，并串成链。文件有变化时，`harness evidence show` 指出是哪个并以 2 退出，`harness dod check` 和 `harness done` 重新运行该检查，引用这次运行的确认或完成声明会被拒绝。旧记录显示为未校验，照常可用。没能保存的产物会列出原因，不再悄悄消失。能写证据目录的人仍可以重建整条链；要能看出这种情况，需要把封印贴到别处（→ [架构](docs/architecture.zh-CN.md#证据用链式摘要封存)）。
- **会话留下的东西会自动归还（#182）。** hook 把 Claude Code 会话启动的后台进程、容器和工作树登记到手头任务名下，会话结束时归还；会话崩溃时由下一次 hook 补上。只处理能证明属于本会话的：可能还在为别人服务的守护进程列为未知，里面还有工作的工作树会保留。**如果你依赖旧行为：** 用 `nohup … &` 启动的服务现在会随会话结束（用 `harness lease add process <pid> --ttl 3d` 保留），你登记的进程、容器、工作树租约到期后不用运行 `harness gc` 也会归还。`[resources] auto_reclaim = false` 关闭（→ [租约](docs/concepts.zh-CN.md#租约与回收)）。
- **机器资源吃紧时提醒（#182）。** 磁盘用到 90% 或负载达到每核 2 时提醒一次，并指出登记的东西占用最多的任务。阈值在 `[resources]` 里。
- **工作跟随 LayerFS 分支，不跟随挂载路径。** 在本机挂载的 LayerFS Workspace 里，批准和已接受的契约覆盖整个 LayerFS 项目；分支换到别处挂载，手头任务仍跟着它。harness 识别不了的 Workspace，契约要等你批准。已在 Linux 上用 LayerFS 2.0.0 实际跑过；macOS 未测试（→ [LayerFS](docs/integrations.zh-CN.md#layerfs--工作区身份)）。
- **验证一个 LayerFS Commit，本机或 Sandbox 都可以。** `harness verify --workspace <sandbox>:<name>` 在那个 Workspace 里运行项目门禁，记录 Commit、root、契约摘要和运行环境。只有文件树完全相同（包括 git 忽略的文件）才复用通过的结果。Sandbox 里不需要安装任何东西（→ [验证一个 Commit](docs/integrations.zh-CN.md#验证一个-commit本机或-sandbox)）。在本机挂载的 Workspace 里，普通的 `harness verify` 现在也会在被忽略的文件变化后重新运行。
- **设计纲要的每条需求都有自己的文档。** 36 条需求各自写明设计、由哪段代码强制、还剩什么、怎么评测（[设计纲要](docs/design-brief.zh-CN.md)）。
  纲要已对照代码重新核对：已建成 10 条，部分建成 23 条，只有建议 3 条。由测试保证纲要、文档和点名的代码一致。
- **设计、评审和测试按改动对象来要求。** 改数据结构、接口契约、基础设施、钱或权限，或项目自己的 `[core]` 路径，任何层级都要由别人读过，每条意见都是一个验收项。改数据结构和契约还要记录决定，改迁移不能只靠单元测试。新增的 `TODO` 要写明归属，`harness task debt` 可以建一个有期限的任务。改文案和日常代码不受影响。**如果觉得太多：** `[dod] disable = ["reviewed"]`，或 `tested`、`debt`。
- **从上线到复盘。** `harness task rollout` 列出这次发什么、还缺什么。`harness retro -t` 用一页复盘一个任务：计划和实际用时、变更、返工、之后的修复和改进项。修缺陷的任务会连到之前改过同一份代码的任务。`harness task improve` 留下有负责人、有期限的改进项。P7 及以上要写明怎么上线（`rollout`）。**如果有未关闭的事故：** 负责根因的任务现在必须有期限。
- **风险多大，就验多深（#185）。** `.harness/project.toml` 的 `[risk.low]` 写明哪些路径的改动只跑自己的轻量检查、不跑门禁；`[risk.high]` 写明哪些改动除门禁外还要多跑检查。高风险检查只有人能豁免，并留下记录。Agent 要扩大 `low` 或缩小 `high` 必须先问。人发话时，`harness task depth` 可以临时调整单个任务。两个表都不写时，行为不变（→ [概念](docs/concepts.zh-CN.md#项目)）。
- **优先级写明理由，人定的顺序有效（#185）。** `harness task new` 和 `harness task edit` 新增 `--why-urgent`、`--why-important` 和 `--harm now|possible`；看板会指出缺少理由的任务。`harness task order` 记录人说过的顺序，只有正在发生的损害能排到它前面。新消息或截止时间让任务前移时，下一次提示会说明。**如果你依赖旧行为：** 条件相同的任务，现在人最近提到的排在前面，以前是最早创建的在前。
- **`harness retro` 显示检查占用的时间比例（#185）。** 从现在起统计每个回合，工具的 hook 要能报告回合结束。
- **桌面 app 预览版，需从源码构建。** `apps/desktop` 显示什么在等你决定、哪些任务 Agent 说做完了但仍有未通过项、
  每一项背后的证据，以及下一个 Agent 从哪接着做。它只读 CLI 的 JSON，不能批准，并内置一个录自真实运行的示例。
  只在 Linux 上运行过，macOS 未测试（→ [桌面 app](docs/desktop.zh-CN.md)）。为此新增 `harness handoff --json`：
  输出上次写入的交接，不写入任何内容。
- **LayerFS 分支验证过才能发布。** Agent 运行 `layerfs branch publish` 时，如果 Commit 没有通过的验证、契约被放宽或 main 已前进，会被拒绝，批准也不能绕过。命令必须写明 Commit 和验证时的 main；通过检查后会询问你，直到三次批准。`harness verify --workspace <sandbox>:<name> --publishable` 是给脚本用的同一检查，并给出命令。删除 LayerFS Store 或项目、用 `--force` 发布，每次都询问；`layerfs workspace exec` 里的命令按平常的规则读取。LayerFS 本身不强制这些（→ [发布前检查](docs/integrations.zh-CN.md#发布前检查)）。
- **找到能验证断言的地方（Refs #189）。** `harness bootstrap --environments` 不运行任何东西，列出仓库的 Makefile 目标和 package
  脚本声明的测试级别、浏览器测试配置、Testcontainers、CI 流水线、compose 服务和 fixture 目录，并指出单元、集成、API、端到端里哪几级
  没有任何东西提到。新增的 `verifiable-environment` 手册讲做法：从断言倒推它在哪一级出错，先找再搭，证明检查打到了目标、也确实会失败，
  那一级在别人手里时尽早请示。
- **一个前台会话可以同时在后台做几个任务（#194）。** `harness lane start <任务> <任务>` 给每个任务一个工作树、一个分支和一个无头 Agent。同时运行几条由时间模式和机器压力决定，其余排队并说明原因，人一句话就能调整（`harness lane limit`）。下一次发消息时，每个结果说一次；只有检查在最终代码上通过才算完成。中途死掉的通道显示为中断，用 `harness lane resume` 接着做。在 Orca 里，由 Orca 建工作树并显示通道。测试时用脚本代替了 Agent 和 Orca（→ [通道](docs/concepts.zh-CN.md#通道同时在后台做几个任务)）。
- **七类角色、拆解和层级建议。** 用 `harness engineer as`（或 `harness setup --as`）选择角色，它决定哪些条目更早要求、报告写给谁看。拆出的每一块写明承接哪些验收项（`harness task fork --carries`），`harness task plan` 显示没人承接的、有风险的和等人答复的。改动超出单个任务时，`harness dod check` 会建议层级。P9 要写明这件事值不值得做。**如果你让 Agent 调低过层级：** 现在要写明你的消息，`harness task edit --layer … --from M-n`。
- **实验：交接后的独立验收与批量提醒（Refs #128、#156）。** `experiments/idv/handoff.py` 拒绝被改动的交接包，只按接收方重新取得的观察判定。两端都是同一台机器上的 Python 进程，两种真实 Agent 工具之间的交接仍未验证。`experiments/att-02` 在合成事件流上对照逐条提醒与决策窗口：主事件流的打断减少一半，但另外 10,000 个合成日中有 10 天新增漏报或超期，因此默认仍为逐条提醒。人的处理时间是模型假设，不是实测。

### Changed

- **复验判定现在必须有验证者留存的运行记录支撑（Refs #19 #21）。** 采用闸门过去信的是一个文件里的两个字符串：谁能写 `<dir>/reverify/report.json`，谁就能把自己写成验证者并写下 `accept`。`harness rsi reverify` 现在在每条记录下来的点运行上声明候选绑定（`rsi.candidate`、`rsi.base_sha`、`rsi.candidate_sha`、`rsi.diff_sha256`、`rsi.fold`、`rsi.arm`、`rsi.point`），并在 `coverage.points` 中携带该折的清单。`harness rsi adopt` 会对着**验证者本人**工程师主目录里的这些记录把判定重算一遍——主目录通过本机花名册找到，绝不通过报告里写的路径——除非 spec 所列的每个点都在每次重复的两个臂上由验证者关于本候选做出的完好记录测量过、其退出码与报告所印的结果一致、且这些结果加起来正是它声称的增益，否则一律拒绝。手写的 accept、证据 id 是编造的报告、只测了一半的折、从另一个候选拷来的报告，都会被逐一点名拒绝。这是一道门槛，不是信任锚：谁能写验证者的主目录，谁就仍然能在那里记录任何东西，而且复验与采用现在必须在同一台机器上进行。**如果你依赖旧行为：** 手写报告不再通过；请用 `harness rsi reverify` 产出，并在本机为验证者建一个自己的工程师（`harness engineer add <name>`）（→ [是什么撑住这份报告](docs/rsi-adapter.zh-CN.md#是什么撑住这份报告)）。
- **RSI 源码候选只有经独立复验才能走到 owner 决策（Refs #21 #19）。** 以前 `harness rsi adopt <dir>` 只凭自身校验就为源码候选提交 owner 决策请示。现在，除非有一份复验报告 accept 了这个候选本身——`base_sha`、`candidate_sha` 和 diff 哈希完全一致，由候选作者之外的验证者产出（报告里的 `parties.author` / `parties.verifier`），且 `verdict.decision` 为 `accept`——否则一律拒绝。拒绝会点名它读的那份报告（缺失、过期、属于别的候选，或是 reject），并引用 reject 的理由与证据 id。`harness rsi reverify` 现在每次运行都演示一次回退并记入报告：没有恢复 base 树的演示，就是验证方读到的一条 reject 理由。**如果你依赖旧行为：** 用 `harness rsi adopt <dir> --reverify <report.json>` 传入验证方报告，或把它放在 `<dir>/reverify/report.json`；v0 候选（`playbook:` / `tool:` / `check:` / `config:`）不变（→ [采用闸门](docs/rsi-adapter.zh-CN.md#采用闸门rsi-011--rsi-004)）。

- **只凭 agent 一句话，不再能关闭验收项。** `harness dod attest` 以前接受任何文字，写「看起来没问题」就够了。现在证据要指明任务开始后一次通过的运行（`E-…`），或人自己的消息（`M-…`），原话会引在记录里。**如果你依赖旧行为：** 只给 URL、文件或提交会被拒绝，做事的会话自己给自己做的 `dod review` 也不算；用 `harness prove -- <command>` 记录一次运行，或在你自己的终端里证明，那里写什么都可以。以前已证明的项仍然有效。
- **改动不能再靠自己放松过的检查来验证。** 契约以前只记住 `make verify` 这条命令，背后的脚本被清空也看不出来。现在，门禁实际运行的内容变了，或改动里测试、断言变少、跳过的测试变多，任务就会多出 `checks` 项。由另一个 agent 会话或人看过后，用 `harness dod attest checks --review <digest>` 记录。**如果你依赖旧行为：** `[dod] disable = ["checks"]` 可关闭该项（→ [概念](docs/concepts.zh-CN.md)）。
- **新建工作树不能再绕过已接受的契约。** 以前新工作树的第一份契约写什么都被信任，在里面放宽 `verify` 不会被问就能通过。现在会和你在该仓库其他检出里接受的内容比较：相同或更严直接接受，更松就问你。**如果你依赖旧行为：** `.harness/project.toml` 比兄弟检出要求更低的工作树，需要批准一次。
- **很长的命令行检查得更快。** 每条内置绊线能匹配的开头只计算一次，不再对行内每条命令重算。14,000 条串联命令在 debug 版里从 2.4 秒降到 0.35 秒。
- **红线先说明再问你，批准时要写出目标名。** Agent 先提交 `harness auth plan <id> --impact … --rollback …`（或 `--no-rollback "<原因>"`）。通知里把 harness 自己读到的内容（例如强推会丢掉的提交）和 Agent 的说法分开。你答复 `approve <id> <目标名>`；写错或没写都不算批准，Codex 卡片和对话框里也一样。同意只管一次，30 分钟内有效，要推送的提交变了就失效。**如果你依赖旧行为：** 用 `harness auth approve <id>` 答复红线的脚本或聊天桥，现在要一并传入目标名。

### Fixed

- **仓库不能再不经询问就去掉自己操作的审批。** 以前已接受的契约不包括 `[tools.<name>]`，从 `project.toml` 删掉 `scenario` 一行，`harness x` 就会不问直接执行。现在去掉或更改审批、删掉这个操作，都算削弱契约：会先问你，你同意之前已接受的审批继续有效。**如果你依赖旧行为：** 用 `harness init --accept` 接受这类改动。
- **仓库不能再取消你要求的审批。** 以前 `engineer.toml` 和仓库的 `project.toml` 声明同名操作时，仓库条目会整个取代你的条目，连 `scenario` 也一起换掉，于是你标明要先批准的操作，`harness x` 可能不问就执行。现在 `run` 仍以仓库为准，两边的审批要求累加。**如果你依赖旧行为：** 从自己的 `engineer.toml` 里删掉那条 `scenario`。
- **不再向 1 号进程发信号（#182）。** 以 root 运行时，如果租约写的是 1 号进程，`harness gc` 和 `harness lease release` 会真的向它发停止信号。现在任何身份下都会拒绝，正在运行这条命令的进程也一样。停止租约里的进程时，会一并停止它启动的进程。
- **被强杀的 `harness verify` 不再占住门禁槽位（Refs #103）。** 门禁进程曾继承自身输出管道的读端，harness 被杀后可能阻塞在写满的管道上，一直占着槽位。现在它的写入会失败而不是阻塞，门禁得以结束并释放槽位。仍在运行的门禁照常保留槽位。
- **Codex 决策卡必须有真实选择（Refs #108）。** 内嵌表单有一个必填字段，缺少它的接受不构成决定，因为设为不询问任何人的客户端可能自行发送。通过 `CODEX_THREAD_ID` 也能识别 Codex 的 shell，门禁也能识别以参数列表传入的仅限人执行的命令。**如果装过这套桥接：** 请重新运行 `sh integrations/codex/install.sh`。
- **连接器工具与命令行一样会询问（#232）。** 通过连接器合并 PR 或 MR，现在和 `gh pr merge` 一样询问，并按仓库记住。飞书/Lark 的 `im_v1_message_create`、Twilio 的 `CreateMessage`、Resend、Postmark、Brevo 发消息，以及发出已保存的草稿也会询问。飞书按接收方累计三次批准。**如果觉得太多：** `disable = ["shared-change.pull-request-merge"]` 会关掉合并询问，命令行也一并关掉。

- **连接器调用按收到的内容判断（#250）。** 通过 GitHub 或 GitLab 连接器推文件到 `main`、带生产 context 的 `kubectl` 和 Helm 工具、发给 Supabase 或 Neon 的 `DROP TABLE`，现在和同样的命令一样询问，红线和长期授权也相同。自己的分支、其他集群和只读操作照常执行（→ [连接器工具](docs/authorization.zh-CN.md#连接器工具)）。**如果觉得太多：** 把沙箱项目或连接器写进 `[environments] local`。

- **按层级要求工程基本功，开箱即用。** P6 及以上，或改动涉及数据库迁移和基础设施时，要写回滚方案；P7 起要记录决定，并在上线后回来看；P8 起要写明受影响的团队；P9 要写明谁迁移、淘汰什么。`harness task watch` 把上线后的观察留成独立任务（→ [工程基本功](docs/fundamentals.zh-CN.md)）。**如果觉得太多：** 用 `[dod] disable` 逐项关闭。
- **从提出疑问到签收。** `harness ask add … --default` 记录由别人拍板的疑问，以及答复前先怎么做；报告会写明是谁定的，或注明只是假设。`harness task card` 用一页显示整个需求。P6 及以上要写明给谁用、不做什么。修缺陷的任务要有同一条命令先失败、后通过的记录。
- **变更：`harness dod attest` 会核对依据。** 消息说这一项没测，就不能再用来签收。P6 及以上引用运行记录时要带 `--quote`，写出能说明这一项的原文。之后有消息改了需求，在它之前签收的条目会重新打开。
- **事故处理。** `harness incident` 新建事故并请人宣布。宣布后最长四小时内，事先用 `harness auth grant --incident` 批准的步骤直接执行。红线照样询问。
- **手工改动生产现在会询问。** 改生产数据库的行、结构或会话，以及打印生产 Pod 的环境变量或 Secret，以前直接执行。**如果觉得太多：** `disable = ["shared-change.sql-production"]`。
- **变更：`kubectl rollout` 和 `helm rollback` 的长期授权只覆盖一个工作负载上的一个动作。** 以前的授权只区分到命名空间，所以会重新询问。
- 修复：删除的验收项编号不再分给下一项；`harness report` 会显示签收依据的内容。

## [0.2.7] - 2026-12-23

### Added

- **在 Orca 里接着上次的工作做。** 点 **Resume work**，直接看当前任务上次检查的结果、证据编号、交接记录和下一步。安装时会尽量自动切到结果终端，重复点击不会并发安装。实验数据保留在主分支，发布标签保留完整 CLI，符合社区商店的包大小限制。

- **只验证改动可能弄坏的部分。** 用 `[[gates.part]]` 写明门禁的各部分及其读取的文件，`harness verify` 和 `harness done` 就只重跑所读文件有变化的部分。变化的文件不属于任何部分时运行整个门禁，`harness verify --whole` 也一样。新增或修改部分要先问人。

- 通过 `harness resource run --adaptive -- pnpm run build` 按 CPU 和内存压力调整前台并发。用[前端基准](docs/host-resources.zh-CN.md)对比直跑、固定限流和自适应调度（#138）。
- **按压力、优先级与父预算调度（Refs #103）。** `harness resource run` 现按主机压力（带迟滞）、交互保留位、带老化的优先级队列和父预算来调度重型前台命令。`harness resource status` 新增 `pressure`（级别 `ok|elevated|critical`、来源、`available`、`changed_at`、`changes` 与原始信号；Linux 读 PSI `/proc/pressure/*` 与 cgroup v2 限制，macOS 读 `memory_pressure` 空闲比例与交换/换出增量，测试可用 `HARNESS_RESOURCE_PRESSURE_FILE` JSON 覆盖；数据缺失按 `ok` 处理且绝不阻塞）、`waiters`（优先级、基础/有效优先级、等待毫秒/秒、父）、`interactive_slots`、`parent_slots`、`aging_per_sec` 与 `heavy_limit`；原有键保持不变。`harness resource run` 新增 `--priority interactive|normal|low`（默认 `normal`）、`--interactive` 与 `--parent <id>`；交互任务使用额外的交互保留槽位（`HARNESS_RESOURCE_INTERACTIVE_SLOTS`，默认 1）并排在重型等待者之前，且不计入重型上限，重型准入在 `elevated`/`critical` 压力下收紧（`slots`、`slots-1`、0；绝不终止运行中的任务）并在有界等待后放行，等待者按 `HARNESS_RESOURCE_AGING_PER_SEC` 老化，死亡等待者被移除，后代共享父预算（`HARNESS_RESOURCE_PARENT_SLOTS`，默认 2）且不会死锁。默认的 `harness resource run -- <cmd>` 行为与嵌套调用拒绝保持不变。`experiments/host-103/` 重放五条竞争轨迹（突发、压力尖峰、饥饿、父扇出、死亡等待者）：交互 p95 为 10 ms，FIFO 基线为 950 ms；压力级别变化上限为 2；低优先级任务在老化下 2600 ms 获准（关闭老化 4000 ms）；由 `rust/tests/host_103.rs` 接入 `make verify`。文档（中英双语）：host-resources、cli；重新生成 `rust/command-line.txt`。

- **研究循环的时机策略守住自己的规则（#90，取自 #207）。** 映射不能再放行时机决定仍要求授权的候选。符合条件的候选中优先选父轮建议的那个。小实验只有在比较得出结论时才算拿到答案；没有结论时可在 `max_attempts`（默认 1）和同一上限内重试，上限现在计入缓存 Token 和未知用量，停止后关闭任务。均为离线测试，没有调用模型。

- **独立交付验收试点 V01–V05（Refs #123–#127）。** `experiments/idv/` 新增验收方一侧（`verifier/`：冻结契约记录并按版本修订、12 例合成留出集与答案、模拟只读探针、两轮离线盲测脚本、中文交付单与结果记录），执行方一侧保留在 `pilot.py`（清单绑定的摘要、三态判定、失效传播、保留 `first_failure` 的 `recheck_only`）。`rust/tests/idv_pilot.rs` 在 `make verify` 中运行公开回归、验收方测试与盲测。离线合成试点：签定身份、探针与时钟均为模拟，不构成真实验收签署。

### Changed

- **红线每次都问。** `money`、`data-loss`、`exposure` 和 `publish` 不再变成长期授权：批准三次、用 `always` 或 `harness auth grant` 都不行，在工具自带的提示里点一下也不够。**如果你依赖旧行为：** `disable`、`decision = "allow"` 和 `mode = "allow"` 不再能关掉它们；用 `[[reclassify]]` 把一个确切目标移出红线，移出后仍然会问。旧的红线授权会保留但不生效，`harness doctor` 会点名。你自己的规则也可以设成红线：`level = "red"`。
- **一次强推或删除多个受保护分支时，全部列出。** 此前只显示第一个。
- **公开口径与当前接线一致。** 能力矩阵不再把 OpenCode 或 GitHub Copilot 的停止列写成尚未接线：两者仍是 `experimental`，在 agent-hooks 或 agentseam 位于 PATH 时走借用适配器。Grok Build 与 CodeBuddy 按公开契约写入 hook。集成全景导语与同页表格一致。Claude Code 的 `disableAllHooks` 为 true 时，`harness doctor` 仍发出警告，并且不再同时把 Claude Code 报成已接入或 OK。README 与命令参考写明 doctor 会报告该键。集成级别未改。
- **ECO-01 补上当前级别说明。** 2026-12-22 的 ECO-01 实测页保留每一个实测单元格，包括把 ZCode 记为当天的 `enforced`。ECO-01 README、两份能力矩阵与设计纲要现在各有一句带日期的当前说明：当前代码与文档把 ZCode 称为 `documented`，因为没有重跑真实 ZCode 会话，且先前卸载把 `hooks.enabled` 留在 true；`harness doctor` 在能读到 Claude Code 的 `disableAllHooks` 设置时报告它；当前代码与文档把 Grok Build、Antigravity 和 CodeBuddy 称为 `experimental`，这三行仍是 2026-12-22 的实测记录；当前代码按公开契约把 Grok Build 与 CodeBuddy 接成 `experimental`；Antigravity 的原生 `hooks.json` 未接线，当 agent-hooks 在 PATH 上时使用借用适配器，级别仍是 `experimental`；OpenCode 与 GitHub Copilot 为 `experimental`，它们的 Stop 并不是简单接上，当前代码安装共享 skill，并且只在 agent-hooks 或 agentseam 位于 PATH 上时使用借用适配器。原先写 doctor 不检查 `disableAllHooks` 的句子，以及保持 ZCode `enforced` 的计划，都标成 2026-12-22 的发现或计划。这 19 个工具的支持并不相同。设计纲要里的级别计数与 `integrations.rs` 一致：二十五个工具，一个 enforced、两个 documented、六个 experimental、十个仅有约定、三个 coexist、两个 bridge、一个 channel。没有把任何工具升到 `enforced`。这次改动没有跑现场模型会话。

### Fixed

- **卸载 ZCode 时还原 `hooks.enabled`。** 此前卸掉 harness 自己的 hook 后，若文件里仍有其他 hook，`hooks.enabled` 会留在 true，看起来像 hook 仍开着。现在卸载会把开关还原为接入前的值。ZCode 仍是 `documented`；此处没有重跑真实 ZCode 会话。

## [0.2.6] - 2026-12-23

- 先写任务标题、检查内容或审批事项，再列编号。自动化脚本可读取任务、证据和审批列表的 JSON 输出。短回答和报告表格也会检查缺少说明的任务编号、提交哈希、UUID 等。

### Changed

- **停止闸门判定同一回合里的每次停止。** 此前在 Claude Code 上只拒绝一次，下一次停止因为带有 `stop_hook_active` 就被放行。现在只有上限能结束回合：没有进展的拒绝三次，同一批未完成项拒绝十次，或一个回合内拒绝十二次（新增 `[stop] max_blocks_per_turn`）。随后任务变为停滞并通知你。进展指未完成项变化、代码树变化或出现新证据，单独一次 `ls` 不再算数。未复核的交付文件也计入同样的上限。等待正在运行的子 Agent 或检查时，每次等待可以暂停一次。
- **hook 响应更快。** 内置绊线的正则改为命令用到时才编译，与命令开头对不上的不编译。4 核 Linux 机器上的 release 版：工具调用前从 83 ms 降到 40 ms，收到消息时从 80 ms 降到 23 ms。你自己写的规则仍在读取策略时编译并报告错误。无法编译的正则按触发处理。
- **`make verify` 用上全部核心。** `scripts/rust-test.sh` 把单元测试分给多个进程，其他测试程序同时运行；列出的单元测试有任何一项没跑就失败。debug 构建会优化依赖。同一台机器上，同样的测试从约 1130 秒降到 132 秒。可用 `HARNESS_TEST_JOBS` 限制并发；在 `harness resource run` 下遵守分到的预算。

## [0.2.5] - 2026-12-23

### Added

- [Codex 授权卡](docs/authorization.zh-CN.md)将宿主一次性决定绑定到仓库及发起请求的工作区，并回读结果（#108）。固定在仓库任一工作区的宿主可展示该仓库任意链接工作树发起的请求（卡片标明发起请求的工作区）；来自其他仓库的请求会被拒绝。`sh integrations/codex/install.sh` 可一条命令安装或刷新这套包与 `harness_approval` MCP 条目。
- **Claude Code 里的面板。** 以插件方式安装后，`/harness-board` 显示等你处理的事项，以及在手任务还差什么；输入框上方有一行简短提示。它可以替你填好批准消息，但只能由你发送。已在真实终端客户端里运行；桌面、VS Code 和手机 app 未验证。

- **给面板或 app 用的 JSON。** `harness board --json` 一次给出打开和已关闭的任务、最近判定、等待中的请求和请示。`auth list`、`auth show`、`ask list`、`evidence list` 和 `evidence show` 也支持 `--json`。它们不运行检查，也不写入任何内容。每组判定都说明代码树此后有没有改过。
- **自动复核交付文件。** 已接入的项目会在停止和完成摘要中识别下载目录里的常用成品及检出目录里的办公文档。下载目录的结构化写入可提前触发。另一有标识的会话须对该版本签收。普通问答和代码引用无需新增操作。

- 任务创建时记录预期交付物。缺少写入回执或文件内容未改变时不能关单。

- 按任务保留远端交付链接，按服务选择是否强制核对回读版本。Stop 重试时仍检查入口。

- **项目规范优先（#163）。** 收到可能的团队要求时，在分流和记忆写入前提示复核。新反馈须指定 `--scope personal|task|project`。项目规则由关联任务检查已提交的 `--rule` 引用。接入项目后，反馈记忆须通过 `--from` 引用个人偏好。旧归类不追溯阻断。

- 现在可以引用与源码同目录的 Python 测试，例如 `test_catalog.py#test_example_matches_export_fields`。

- 接入指引要求为可自动检查的团队规则增加或复用回归测试，并验证故意违反规则时测试会失败。

### 变更

- **CLI 起不来时，`harness doctor` 不再把该工具报成已接入。** 磁盘上的目录仍可被发现，CLI 起不来的警告也保留。即使 hook 已经写好，doctor 也不再同时报该工具已接入或 OK。集成级别不变。

- **README 第一幕。** 开场演示改成公司闭环里已经转起来的第一席：支付重试的目标、机器可核对的完成标准、绑在提交上的证据、不可撤销操作上的人类拍板，以及下一场会话打得开的交接。安装仍放在路线图之后。

### Fixed

- **`harness done` 调用的命令不读输入时也能正常结束。** 任务召回、通知或归档命令没读输入就退出时，可能让 harness 自己也无声退出：任务已关闭，但之后的步骤没有执行。

- **在 git 索引写入的同一秒内做的等长修改不再漏掉。** 作为判定缓存键的代码树标识可能漏掉它，从而复用旧的通过。

## [0.2.4] - 2026-12-23

### Added

- 先写业务含义，重要编号紧跟其后。短回答里单独出现的数字接口编号也会触发检查。已有用户重新运行安装程序即可更新由 Harness 管理的指令。
- **复核交付文件。** 用 `harness dod review D1 --file result.pdf` 在已有人工验收项上发起独立复核。可用 `--against` 和 `--extract` 查看文字增删。任一输入文件变化后需重新验收。
- **Issue 11 上现在就能诚实补上的缺口，没有把任何工具升到 enforced。** README 与集成页的级别与 `integrations.rs` 一致。ZCode 现为 `documented`：hook 按已记录契约安装，此处没有重跑真实 ZCode 会话，先前的卸载把 `hooks.enabled` 留在 true。能力矩阵在 ECO-02 之后不再写 Gemini CLI 尚未接线；级别仍是 `experimental`。`harness doctor` 在能读到 Claude Code 的 `disableAllHooks: true` 时报告它，并在目录在但 CLI 起不来时如实报告。Grok Build 与 CodeBuddy CLI 按公开契约接入 experimental hook。Antigravity 的原生方言仍未接线；agent-hooks 在 PATH 上时可安装其适配器。这次改动没有跑现场模型会话。

## [0.2.3] - 2026-12-23

### Added

- **按位置的门禁槽位（Closes #9）。** 一个位置默认同时接纳两路重门禁，因此 `harness verify` 在不同检出之间保持并行。项目验证门禁在运行时占槽；`make verify` 经 `harness queue run -- make verify` 进入同一队列。`harness queue status` 显示持有者和等待者，以及 pid 和进程组。持有者已死且门禁进程组已消失时回收槽位；等待者超过 TTL 仍不刷新心跳时被丢掉。`HARNESS_PLACE_SLOTS` 设置数量。交接刷新和 checkpoint 使用与其他共享写入相同的咨询锁。journal 追加仍不加锁：并发追加测试里每一行都完整可读。

### Fixed

- **`make verify` 期间 RSI-016 结果文件保持完整 JSON。** `experiments/rsi-016/policy.py` 先写同目录临时文件再改名覆盖目标，读取方不会看到 `Path.write_text` 截断后正在重写的空文件或半截文件。`rust/tests/rsi_016.rs` 也让 Python 测试套件和 `replay.sh` 依次运行，因为回放会改写测试正在读的同一批已提交 `results/` 文件。

## [0.2.2] - 2026-12-23

### Added

- **前端子模块初始化实验（P1-1，#102）。** `experiments/host-102/` 新增可离线复跑的实验：按路径选择性初始化前端子模块、核对 gitlink、固定版本冻结离线安装、共享 pnpm 内容存储并隔离各 checkout 可写树、覆盖子模块内容（含脏输入）/lockfile/workspace 清单/补丁/Node ABI/包管理器/OS-架构-libc/构建参数与相关环境的复用键（缺输入即 miss，秘密不进 key 与日志）、按 key 串行填充、原子发布与容忍生产者失败，以及纯后端任务路径。`sh experiments/host-102/replay.sh` 跑通 24 个测试与两臂基准；`rust/tests/host_102.rs` 接入 `make verify`。未改 Rust 产品代码或 CLI。
- **SELL-08 把客户试用窗口带进 RSI 排期（`experiments/sell-08/`，issue #89）。** 仅合成数据的离线演练（不发布、不联系客户、无遥测、不花钱）：每个需求一份可回放请求，写明问题证据、观察窗口起止与时区、准备与复验耗时、错过窗口会失去什么、最小可回退替代动作和负责人；首次合格交付、再次使用和付费分开记，未知金额写 `unknown`，绝不写 0。同一需求给出两份只差时间窗口的样本：尚有余量且上游有可核对改动（`4c53dae` 的私人黄金席位根）时暂缓完整开发；窗口提前到下次复查之前时立即重评并安排可回退小试验（塞不下时交负责人），重型功能继续等。反例：复述测试未过先改说明；没有需求证据就停止扩张；仅当真实交付受阻且可复现才交 Builder；互动量绝不折成收入。同一机会只入队一次（`Q-aefc97d3`，`source_kind = trial-window`，形状同 `evolve queue` 条目，估算未知、分数为 null）；窗口到期保存错过 / 如期 / 未知，用下轮相同试用动作核对预计等待损失，并记录决策前后的排期（错过会把下一次排期改为 `hand_to_owner`）。`samples/timing.json` 经 `harness evolve queue --timing` 回放。测试：`experiments/sell-08/test_sell08.py`（20）、`rust/tests/sell08.rs`（3）；未改动 Rust 产品命令。
- **SELL-02 第二家公司部署成本模型（`experiments/sell-02/`，issue #33）。** 一次离线、只用合成数据的试算：第二家公司部署花什么、何时回本。四类成本（一次性配置、持续管理、模型费用、客户专属资产；37 项，7 项未知留 `null`、绝不为 0），每个实测数字在 `inputs/sources.json` 里绑定上游文件（344 条事实，`validate` 重新回读）。用 RSI-012 的两套相反审批规则做「手工配置 vs 复用机制」同等质量对照：A Helioscope Press 两者都是漏审 0/8、误拦 0/5，复用检查 49.35 ms vs 手写 196.91 ms（-74.94%），接入 0 owner 分钟（手写 1.0 估计分钟）；B Bramble Hollow 复用是空操作（把 A 的检查抄给 B 会误拦 7/7）。第二家公司的 Org Pack 草案成功那次调用更贵（$3.0385 vs $2.3274）、含失败尝试则更便宜（$6.0721 vs $6.7172）：没有一致证据表明第二次部署更便宜。5/20/100 个任务的回本网格里 5 个场景可回本（低投入 0.17–1.75 次、高投入 0.32–3.26 次合格交付）、3 个永远无法回本（单 lane，或低时薪撞上模型预算上限）。可带走资产清单（11 项；任务包不携带的 10 项与 `harness::bundle::NOT_CARRIED` 对齐）、停服清单、12 行试点验收表与 12 条仍需真实客户验证的假设。测试：`experiments/sell-02/test_sell02.py`（23）与 `rust/tests/sell02.rs`（3）；重放 `sh experiments/sell-02/replay_sell02.sh`。未改动 Rust 产品代码；市场验证保持待办。
- **租约环境与前端缓存/服务复用（P1-3，#104）。** `harness lease add` 新增可选参数 `--env <name>`（`dev`、`staging`、`prod` 等），
  记录在租约上（为空时不写入，旧的 `leases.json` 记录与输出保持字节一致），`harness lease list` 以 `[dev]` 显示。
  一条租约现在写明其任务、检出（`root`）和环境，因此同一端口或浏览器 profile 名在两个环境里是两样东西，而不是一样。
  `harness gc` 与租约释放行为不变：仍有活跃消费者（活着的进程、未到期的租约、未关闭的任务）的租约保留；崩溃拥有者的租约
  立即到期并执行其登记的清理命令。离线实验 `experiments/host-104/` 验证缓存与服务规则：按全部输入寻址的不可变构建缓存
  （输入变化或缺失即 miss；只读缓存在不同检出间复用，而可写输出留在各自检出本地）、按任务/检出/环境登记的端口、浏览器
  profile、watcher 与开发服务器，以及回收后不留未认领监听——实测的热/冷构建耗时与空闲进程数同模拟值分开标注。测试：
  `experiments/host-104/tests/test_host104.py` 与 `rust/tests/host_104.rs`。
- [主机资源管理](docs/host-resources.zh-CN.md)。支持在 macOS 和 Linux 上查看前台任务、跨工作区限制重命令并发并回收闲置临时目录。

## [0.2.1] - 2026-12-23

### Added

- **[Orca 插件](orca/README.md)。** 可从侧栏安装完整 CLI、接入已检测到的 Agent，并初始化工作区或恢复任务。插件和 CLI 共用同一发布标签。
- **有期限、带补偿控制的豁免（Item 37 第 3 批，负责人 2026-12-22 批准）。** `harness dod waive` 新增可选
  `--until <when>`（与 `--due` 相同的时长、时钟时间和 ISO 日期；过去的时刻会被拒绝）、`--compensate "<control>"`
  和 `--because <class>`（按项目的 `[priority] ladder` 校验；未知等级会被拒绝并列出允许的等级）。`Item` 用 serde
  默认值与空值省略保存 `waived_until`、`waive_compensate` 和 `waive_because`，旧的 `task.json` 记录和普通的
  `dod waive --why` 保持字节一致。到期的豁免会自行重新打开：`evaluate` 将该项返回为失败判定，详情写明
  `waiver expired <when>` 以及补偿控制和原始原因，因此 `harness dod check` 以非零退出、`harness done` 不能关闭、
  停止闸门拒绝停下。首次看到到期时（在 `dod check`、`done` 或停止闸门中）会创建一个排队中的后续任务
  `Re-check waiver <item> on <task>`（验收：被豁免项已修复或豁免已续期），不抢占焦点，其 id 记在该项上
  （`waive_followup`）并记录 `dod.waive_expired` 日志；再次调用不会重复创建。`harness task show`、
  `harness dod list`、会话简报、交接和关闭记录显示 `waived until <when> (because <class>; compensate: <control>)`
  或 `waiver expired <when>`；`harness record` 按等级统计豁免项。文档（中英双语）：概念、授权与 cli；重新生成
  `rust/command-line.txt`。
- **`hygiene` 之上的阻塞证据（Item 37 第 2 批，负责人 2026-12-22 批准）。** `harness task block` 新增
  `--tried "<在自己权限内已经尝试过的路径>"`（可重复）和 `--why-human "<为什么尝试过的路径都无法解决——只有人能提供什么>"`。
  任务的 `severity` 高于阶梯最低级（`incident`、`exposure`、`gate`；自定义阶梯则为最后一级之上的等级）时，缺少至少一条
  非空 `--tried` 或缺少 `--why-human` 会被拒绝并点名缺少的标志；没有 severity 或处于最低级的任务仍像以前一样只需
  `--reason`/`--need`，`--reason`/`--need` 以及 `[gates].require_block_recommendation` 的检查保持不变。`Blocked` 用
  serde 默认值与空值省略保存 `tried` 和 `why_human`，旧的 `task.json` 记录与不带这两项的阻塞保持字节一致。停止闸门会拒绝
  一个高于 `hygiene`、阻塞记录缺少任一项的任务停下，提示点名标志与等级（与其他原因一样计入现有停滞上限），两者都记录且
  已发请示后放行；阻塞提示对高于 `hygiene` 的任务点名 `--tried`/`--why-human`。`harness task show`、会话简报（默认与裁剪
  版式）、交接托管块和 `harness board` 显示尝试过的路径与 why-human，为空时输出不变。文档（中英双语）：概念、授权与
  cli 说明现在强制什么；重新生成 `rust/command-line.txt`。第 3 批（`dod waive --until/--compensate`）随后跟进。
- **优先级阶梯与任务 `severity`（Item 37 第 1 批，负责人 2026-12-22 批准）。** `.harness/project.toml` 新增可选的
  `[priority] ladder`：按优先级从高到低排列的等级，默认 `incident > exposure > gate > hygiene`。`harness task new`
  和 `harness task edit` 支持 `--severity <class> [--severity-evidence "<事实>"]`：高于阶梯最低级（默认 `hygiene`）
  的等级缺少非空事实时被拒绝，不在阶梯上的等级被拒绝并列出允许的等级，`--severity none` 同时清除两者。
  `severity` / `severity_evidence` 存于任务记录（为空时不写入，旧记录保持字节一致），显示在 `task show`、会话简报
  （同时打印阶梯与门禁冲突规则）、交接和关闭记录中（`harness record` 按 severity 统计关闭任务），`harness board`
  先按等级排序：`incident` P1 排在 `hygiene` P0 之前；没有任何任务带 severity 时看板输出不变。`harness doctor`
  打印当前生效的阶梯。文档（中英双语）：阶梯与门禁冲突默认规则（较低级门禁若为防较高级伤害而设则不算冲突——先找同时满足
  两者的路径；否则按较高级处理并记录例外）。第 2 批（`task block --tried/--why-human`、`dod waive --until/--compensate`
  的强制）随后跟进。
- **研究排期（#86）。** `harness evolve queue --timing FILE` 解释为何现在做、先试、等或停止。原排序与预算不变。
- **两种工具的共用适配演练（#91，ECO-02）。** `experiments/eco-02/` 在同一个交接任务上试一条借用适配器共用路径（一份 `~/.agent-hooks/hooks.json` 条目、一份共享 skill、一份项目契约），覆盖两种自带原生 hook 的工具——Gemini CLI 0.74.1 与 OpenCode 2.6.5：第一名 worker 打通 Gemini CLI 并做到 D1；第二名用 OpenCode 复用同一套接线，导入任务包、做到 D2 并关闭任务。真适配器不在本机 PATH 上，用标注的替身（`stub/`）代替；级别保持 `experimental`。回放校验交接完整、外部 hook 保留、只有一条 harness `Stop`、回滚可用、失败例、一次相关升级与一次无关升级、带 `harness evolve queue --timing` 回放的暂缓记录，以及一张独立接入基线与人工分钟都为未知（不写 0）的成本对照表。决定：保留自研适配胶水（`adapter_wire` + `normalize_borrowed_payload`），等真适配器实时跑通后再议删除；退出在内核里造原生方言的想法。`sh experiments/eco-02/replay_eco02.sh`；`rust/tests/eco_02.rs` 在 `make verify` 中运行 107 条离线校验与 11 条测试。
- **升级闸门（Escalation gate，P5–P9）。** `harness task escalate --layer <above> --why "<the root cause>"`
  记录任务的根因位于其层级之上。任务随后增加一项 `escalation` 完成标准，在任务提升到该层级
  （`harness task edit --layer`）或携带升级信息的请示发送给该层 owner（`harness ask send`）之前
  不能关闭；`[dod] disable = ["escalation"]` 可关闭该项。会显示在 `task show`、会话简报和交接中。
- **会话简报版式：`[brief] mode = "trimmed"` 与 `harness brief --mode trimmed`（RSI-008，Refs #24）。** 第二种简报版式把四个冻结的必须项放进预算永不丢弃的必须项块——授权（`Auth:`：按 id 列出所有待批准请求与项目契约状态）、目标、未完成完成标准项、交接中的下一步（以及阻塞任务的原因与所需）——可选项压缩后仅在放得下时追加；恢复或压缩的会话省略提醒行（`Tool:`、`Skills:`、`Method:`）。默认仍是已录制版式（`mode = "default"`），逐字节不变；显式 `--mode` 优先于配置文件，配置里的未知值回退到 `default`，未知 `--mode` 是用法错误。`brief::must_have_problems` 返回简报文本缺失的冻结字段（实验的否决检查器）。裁剪版式在长多层级任务上实测少 25% 字符、其恢复会话少 33%；假设、冻结集、留出与结论见 `experiments/rsi-008/`。
- **可移植任务包：`harness task export` / `harness task import`（2026-12-21 负责人决定，第 3 项：「只在 engineer home，加 task export / import」）。** 任务记录只保存在工程师主目录；没有仓库内镜像（`handoff.in_repo` 仍未实现，项目里的 `[sync]` 被忽略），任务记录永不提交。把任务迁移到另一台机器或另一位工程师，是显式的任务包——一个普通 JSON 文件，schema 为 `harness.task.bundle/v1`：
  - `harness task export <id> [--out FILE]` 写出任务记录（`task.json`）、交接（`HANDOFF.md`）、请示（`asks.json`，如有）以及任务引用的每条证据记录（`meta.json` 和 `output.log` 以 base64 内联，每个文件绑定 SHA-256 摘要与字节数，另含证据 id、项目、日期、退出码与 head）。不带 `--out` 时任务包以 JSON 写到 stdout，便于重定向。任务包在文件和命令输出中都会说明它**不**携带什么：租约、授权请求与授权、焦点指针、其他任务、记忆与教训、收件箱消息、日志、证据产物与会话记录、微变更账本、EKB 发布记录，以及工程师的身份与策略。
  - `harness task import <bundle> [--to <engineer>] [--root PATH]` 在写入任何东西之前校验整个任务包：schema、任务 id 形态、任务记录本身、请示、每个证据文件的大小与 SHA-256，以及每条证据摘要与其 `meta.json` 一致；它会拒绝被篡改的摘要、缺失的必需文件、未知 schema、非法 id、任务包未携带的证据 id、已存在的任务 id（同一任务包第二次导入会报告已存在且不做任何更改），以及已存在但内容不同的证据 id。它把 `root`（及每个基线的 `place` 摘要）重指向本地检出——当前目录所在的仓库——在任务包的 root 在本机不存在时要求 `--root PATH`；记录被放进接收工程师的主目录（本机另一位工程师用 `--to`，与 `task transfer` 相同，跨组织会被拒绝），证据 id 保持不变，证据记录写入该工程师的 `evidence/<project>/<day>/<id>/` 并带索引行。导入即复制：发送方的主目录不被触碰。
  - 证据索引写入器（`evidence::write_in`）、任务包检查以及黄金用例（`tasks-v1/task-export-import`）覆盖往返、篡改、缺失文件、schema、id 冲突、`--root`、`--to` 与重复导入。
- **`harness sync` 及其帮助文本现在说真话。** 命令打印：任务记录和交接位于工程师主目录，永不提交（没有可同步的东西），并指向 `harness task export` / `harness task import` 来迁移任务；帮助文本和总览不再写「提交并推送任务记录与交接」（`done --no-sync` / `checkpoint --sync` 说明它们仅为兼容保留）。仍然把任务记录放在仓库 `.harness/tasks/<id>/` 下的文档（`docs/concepts.md`、`docs/configuration.md`、`docs/architecture.md`、`docs/data-organization.md`、`docs/authorization.md`、`docs/integrations.md`、`docs/design-brief.md`、`rust/PORTING.md`）已修正。
- **SELL-04 补漏：#18 的测量保持占位，回放检查它恢复时读到的交接（Refs #35）。** 工作示例机会记录及其模板使用 `opp-20261221-parallel-verify-wait`（#34 问题卡的 id），并把 #34 列为问题来源；新增的 `measurement` 段承载 #34/#18 的四个指标（`wait_minutes`、`rerun_count`、`human_minutes`、`misused_result_count`），一律为 `pending` 占位——`value: null` 且 note 写「待 #18 实测」——绝不当作实测数据。校验器拒绝带值的占位或缺该 note 的占位，也拒绝缺数值或缺已记录证据的 `recorded` 指标（`measurement.<metric>.value` / `.evidence` → `evidence_required` / `blocked_effect_claim`）。回放现在用 `harness init` 写出临时项目契约，并在每次 checkpoint 以及恢复已关闭任务时运行 `harness handoff --check -t <task>`，因此恢复读到的是检查过「当前且可移植」、且仍点名 `opportunity_id=…` 的交接；下一条任务的 checkpoint 跨多次运行只写一次。测试：`experiments/sell-04/test_validator.py`（26 个测试）；文档：`experiments/sell-04/README.md` 与 seller-workflow pack 绑定说明。
- **双语文档（Refs #53）。** 仓库根目录（`README.md`、`CONTRIBUTING.md`、`SECURITY.md`、`CODE_OF_CONDUCT.md`、`AGENTS.md`、`CHANGELOG.md`）与 `docs/` 下的全部文档均提供简体中文版（`<name>.zh-CN.md`），两版顶部都有语言切换链接；`rust/tests/docs.rs` 中的 `every_english_document_has_a_synced_chinese_edition` 在译本缺失、为空、缺少切换链接，或标题结构与代码块数量与英文版不一致时报错。`experiments/` 下的实验记录属历史产物，保持纯英文；范围与理由写在 `docs/README.zh-CN.md`。未改变 Rust 产品行为。
- **RSI-007 Gear ACE 适配器实验（`experiments/rsi-007/`，issue #23）。** 一个外部进程适配器通过 `testing` 手册驱动固定版本的 Gear v0.2.5 ACE 状态机（`rsi-gear` 0.2.5，tag `v0.2.5`，提交 `cb89ebaf8602b613682d41e501d3e549246b8e1c`；带哈希校验），并产出能被 `harness rsi check` 验证的 `harness.rsi.candidate/v0` manifest：一个离线 fixture（模拟，无模型、无网络）、一条失败降级路径，以及在同一批次/同一模型/同一预算下直接提案与 ACE 的对比（负面结果：baseline 2/3，直接提案 1/3，ACE 提名 anchor 2/3）。没有向 Rust 二进制或其依赖加入任何东西。
- **关闭记录——模型更换后仍然存在的工程师成长记录（item 4）。** `harness done` 现在在任务关闭后立即向工程师主目录日志写入一条 `closure` 行，全部来自二进制已持有的记录：任务、项目、提交与关闭时间；会话的 Agent 与模型（`session.start` 日志行现在也带 `model`）；每个完成标准判定及其 id、来源、状态、证据 id、退出码和提交；该任务的 evolve 信号计数（手工修复、停滞、纠正、断言）；停止闸门拒绝次数；归因到任务的人类消息（总数、决定、反馈）；授权请求/批准/拒绝。退出码与提交直接写在行上，使事实在证据保留期之后仍然存在。`harness record [--period 7d|14d|30d] [--project <id>] [--json]` 是只读报告：按项目，把当前周期与上一个等长周期对比——已关闭任务（分母）、每个已关闭任务的纠正、停止闸门拒绝、无支撑断言和决定、每个保留检查的命中（受阻 vs 通过，来自证据索引中标签为该检查 id 的行），以及授权使用情况。一个周期少于 3 个已关闭任务时打印「不可比较」；跨模型更换的周期按模型分别并列报告，绝不跨模型当作一条趋势。没有综合分，也没有自动放松；没有 closure 行的旧日志仍可用（从 `task.state` done 行推导）。文档：[关闭记录](docs/record.zh-CN.md)。
- **在同一任务上比较两个 harness 二进制（RSI-002）。** `harness rsi compare --plan <file> [--bins <dir>] [--out <dir>] [--only <id>] [--dry-run] [--json]` 在一个 fixture 任务上运行基线和候选 `harness` 二进制——同起始提交、同 prompt、同模型、同 `--max-budget-usd` 预算和墙钟超时——每次运行都在全新的无头 `claude -p` 会话里，各自拥有位于 `--out` 下的临时 `HOME`、`HARNESS_HOME` 和工作副本（真实的 `~/.harness` 和 Agent 工具设置从不读也不写）。计划文件（`harness.rsi.compare.plan/v1`，起步样例在 `examples/rsi-compare-plan.json`）指明各臂、每臂运行次数和比较项：用于估计噪声带的 A/A 对（同一个二进制跑两次）、一个已知修复和一个故意降级的样本。每次运行后，用该臂的二进制或固定的评估器（`evaluate_with`）评估完成标准项；报告（`harness.rsi.compare.report/v1`，`<out>/report.json`）按运行记录二进制/fixture/prompt 哈希、起始提交、模型、CLI 版本、argv、墙钟时间、超时、token 与厂商成本（无结果时记为未知，绝不为零）、停止 hook 拒绝、拒绝批准、待批准项以及每个完成标准项；按臂记录作为分母的尝试次数（含失败和超时）与各项通过率；按比较项记录逐项 diff、`task_done`/`completed` 结果、成本/token/墙钟/噪声带指标、期望判定与结论。同一臂多次运行之间发生翻转的项、没有两次 A/A 估计的比较项，以及落在 A/A 范围内的指标都会标记为 `待复验`（退出 2）；任何结果都不会被自动采用（`adoption.auto: false`）。演示（A/A、owner-map 修复 `8b4c710`、owner 门禁对每次跨 owner 改动都失败的降级二进制）在 `experiments/rsi-002/`。
- **SELL-07 市场反馈闭环（`experiments/sell-07/`，issue #38）。** 离线反馈闭环把一轮的漏斗结果变成一项 Builder 排期决定，并在下一轮重新测量同一指标。`FREEZE.json` 在试运行前冻结预算、7 天观察窗口、10 个百分点最小有意义差异、阈值和停止条件（`frozen_at` 2026-12-21T16:54:00Z，早于试运行的 `started_at`）；`rules.json` 把结果映射到具名动作与负责人（认知缺口 → `change_the_message`；发布失败 → `change_onboarding`；真实交付失败 → `candidate_for_25`；没有需求证据 / 需求偏弱 → `pause_expansion`；需求信号 → `continue_next_round`；证据不足 → `hold_and_remeasure`），每个都带反例。`feedback.py` 检查冻结（规则哈希、生成器哈希、冻结摘要、冻结路径、先冻结后运行），应用规则（`decide`）并重新测量同一指标（`remeasure` → keep / revert / insufficient）。在合成试运行上（SELL-06 `funnel.py` + SELL-05 `try.sh` 在临时目录中），A 臂转化 21/42 = 50.00 %（`demand_signal`），B 臂 0/40 并有 18 次不合格尝试（`delivery_failure`）→ Builder 接受、RSI 确认 → 为 #25 产出候选 `Q-sell07-6551e9c5`（无法估计处预算为 unknown，`evolve_entry` 形状同 `evolve queue` 条目）；下一轮演练 0/40 → 12/40 = +30.00 pp → `keep`。仅合成数据：市场验证保持 TODO，试用永不算购买，未发布、未联系任何人、无遥测；测试：`experiments/sell-07/test_feedback.py`（15）与 `rust/tests/sell07.rs`。未改动任何 Rust 核心命令。
- **源码候选的独立复验（RSI-011，issue #21）。** `harness rsi reverify <dir> --spec <holdout.json>` 在验证方一侧的冻结 holdout 折（隐藏回放种子加验证方 shell 检查）上，针对由候选 base 与候选提交构建的二进制配对执行 `repeats` 次。它报告质量（配对差值均值）、噪声（差值离散度、标准误、翻转点）和额外成本（评分器与构建秒数、调用次数），为每次运行引用证据 id，并对照预先声明的 `min_gain` 与 `min_repeats` 判定 `accept` / `reject` / `insufficient-evidence`。Diff 筛查拒绝针对样例硬编码、跳过验证和增加人工负担；折使用在 `rotate_after` 次后轮换；提案方拿到不含隐藏 id、检查 id、断言文本或证据 id 的摘要。见 `docs/rsi-adapter.zh-CN.md#独立复验rsi-011` 与 `experiments/rsi-011/`。
- **Worker 记录——Agent 工具换了，同一份工作继续（ORG-02，Refs #29）。** `harness worker init --org <id> [--owner <id>] [--round <id>]` 在工程师主目录写入 `worker.json`（schema `harness.worker/v1`）：worker id、组织、负责人、工程师、可选轮次、执行记录、交付物和 `migrated_from`。`harness worker use <tool> --version <v> [--model M] [--task T] [--evidence E] [--round R] [--note TEXT]` 追加一条带版本的执行步骤（工具、版本、模型、任务、会话、证据 id、`engineer.toml` + `policy.toml` 的权限摘要、做了什么）并设置 `current`；它永不写权限文件。`harness worker deliver <path> --delivery <key> [--evidence E] [--task T] [--root DIR]` 记录一个用 SHA-256 内容寻址、归属一个交付键的交付物；相同内容不重复添加，内容变化是同一交付物的新修订，同键下第二个文件是同键的第二个交付物——一个交付键对应一行账本，只计费一次。`harness worker show [--worker <name>] [--json]` 读取负责人、当前工具、执行记录、交付物、从轮次账本读取的预算余额（不复制进记录）、从任务记录读取的未完成项以及证据 id；`harness worker check` 校验 schema、id、执行顺序与版本（`unknown` 版本算问题）、权限摘要（人工编辑会被报告，不回滚）、磁盘上的交付物、证据 id 和 `over_budget`（有问题时退出 2）。跨组织访问被拒绝（退出 4，`cross-organization access refused`）：对 worker 记录指向另一组织的工程师执行 `worker show|check --worker`、`evidence show <id>` 和 `task transfer` 均被拒绝，`board --team` 按名字和组织列出该工程师并显示 `another organization — not shown`，不读取其任务。没有 worker 记录的主目录没有组织，旧 Engineer 数据照旧可读；`harness worker migrate --org <id> [--from <dir>] [--write]` 从旧 Engineer 数据派生 v1 记录（`migrated_from` 保留旧文件名、id 和名称）。层级记分板在存在 worker 时点名其 worker id。演示 `experiments/worker-01/` 运行一个研发任务和一个非研发任务，每个任务先由 Claude Code 无头执行、再由 Codex CLI 无头执行，共用同一记录；迁移样例在 `experiments/worker-01/migration/`；`rust/tests/worker_record.rs` 检查样例与录制结果。文档：[worker record](docs/worker-record.zh-CN.md)。
- **从失败、纠正和上游变更生成的调研队列（RSI-009，Refs #25）。** `harness evolve queue` 把记录折叠为排序后的候选，每个候选带来源（证据 id、停止闸门标记、消息 id、提交，或自任务基线以来移动过的上游 pin）、假设、预期影响、重复次数、实验预算和证伪条件；记录无法估计的量标为 `unknown` 并附原因，绝不为 `0`。排序公式为 `重复 × 影响 ÷ 验证成本`（验证成本 = 实测运行时间中位数），未知分数排在最后，每个条目附理由；`--json`、`--all`。`evolve list` 现在统计每一次停止闸门拒绝（`stop.block` 以及 `stop.stall`），并把一次拒绝同时报告的标记合并为一个停滞；同一时刻的拒绝合并为一条队列事件（标记即证据），多个任务撞上的同一面墙是一个候选，同一命令的手工修复合并，同一任务每天的断言合并，同一上游 pin 区间跨任务合并，队列条目会打印它所折叠自的 `evolve list` 候选的 `V-…` id。`harness evolve reject <id> --reason` 把假设移出队列直到出现新证据（`--undo` 撤销）；`harness evolve queue` 的 `--slots`、`--explore`、`--no-explore` 和 `--manual` 保留探索份额（默认 20 %）并接受人工评分；`harness evolve review <id> [--round <id>]` 把预测的影响、验证时间、token 与成本和经济学轮次的结算以及之后记录的证据比较，并保留评审（`--list`）。历史样例及前三名在 `experiments/rsi-009/`。
- **按检出记录手头任务（Refs #9，第 2 步）。** `paths::checkout(root)` 用检出 git 目录的短摘要标识检出（主检出 `.git` 与各链接工作树 `.git/worktrees/<name>` 各不相同），手头任务按检出存放在工程师主目录的 `tasks/focus-<checkout>`。同一仓库的兄弟工作树各自保留自己的手头任务：hook（`in_hand`、停止闸门、会话启动、prompt、pre-tool、pre-compact）、简报、看板、时钟以及命令（不带 `--task` 的 `verify`、`dod`、`done`、`checkpoint`、`handoff`、`prove`、`task list/focus/unblock`、`economics`、租约、请示）都解析它们所运行检出的焦点。`in_hand` 回退（「唯一活动任务」）和停止闸门的队列（`next_in_queue`）只考虑根植于同一检出的任务。`task new`、`task focus`、`task unblock`、`task done`、`task cancel`、`task pause` 和 `task transfer` 会更新按检出的焦点：关闭、暂停或移交任务会清除所有点名它的检出焦点，而在一个检出里执行 `task focus` 只暂停该检出原本的手头任务。旧的单一 `tasks/focus` 仍作为回退读取，只对它点名任务所属的检出生效（无法归属时为该主检出），且永不被链接工作树信任。向后兼容已有工程师主目录。
- **按检出的完成标准状态，在锁下合并（Refs #9，第 3 步）。** 判定缓存（`dod-cache.json`）、最近判定（`dod-last.json`）和检测到的门禁（`gates.json`）从 `projects/<project>/` 移到 `projects/<project>/checkouts/<checkout>/`，以检出 git 目录摘要为键：同一仓库的兄弟工作树不再看到或覆盖彼此的缓存通过结果、最近判定或检测到的命令。每次写入都是带锁的读取-修改-写回（`util::update_json`）：`Evaluation::finish` 把新回执合并进磁盘缓存（保留最新 200 条），`gate_for` 在锁下插入检测到的命令，`remember` 在锁下替换 `dod-last.json`；读取保持无锁。已有工程师主目录继续可用：旧的跨项目 `dod-cache.json`、`dod-last.json` 和 `gates.json` 只作为一次性种子，给旧 `dod-last.json` 点名的任务所属检出（无法归属时为主检出）；其他检出永不信任它们，它们也留在原地。
- **按检出的项目契约与批准（Refs #9，第 4 步）。** 已接受的项目契约按检出保存在 `contracts/<place>.json` 的 `checkouts/<checkout>` 下：`contract::stored`、`in_force`、`review`、`dispute` 和 `accept` 读写发起调用的检出的记录，每次写入都是带锁的合并（`util::update_json`），两个检出同时接受时两份记录都保留。在一个工作树里接受或收紧契约，不再变成兄弟工作树的已接受契约；旧的位置级记录只作为它自己检出的种子（其记录的 `root`，否则为主检出），并在该检出首次写入时并入 `checkouts`。授权请求记录其来源项目根的 `checkout`（项目之外则省略）：`file_request` 在同一检出内去重，两个检出里相同场景与范围是两个请求；`harness auth list` 用的 `auth::pending` 仍覆盖整个项目，`auth::pending_for` / `requests_for` / `find_for` 则把完成标准的 `approvals` 项、契约退役和被拒改动的查找限定在发起调用的检出。三次批准后的长期授权计数和授权本身仍按项目（位置：仓库及其工作树）计算，因为授权覆盖每个检出；兄弟检出里对同一问题的批准会累加。此改动之前的请求没有 `checkout`，归主检出。黄金用例 `hooks-v1/pre-tool-refusal` 与 `hooks-v1/post-tool-grant` 已重新录制（请求记录现在带 `checkout`），归一化器把其摘要遮蔽为 `<CHECKOUT>`。
- **停止闸门：带未完成清单的完成断言被拒绝；没有任务的会话同样被拦住（issue #41）。** 最终消息声称达成结果，同时列出尚未完成的内容（「遗留」「remaining」「pending」「follow-up」「TODO left」——在标签下或作为列表项），不再放行：停止闸门拒绝一次，并要求未完成内容结构化——在任务上用 `harness task block --reason ... --need ...`，或用 `harness task new` 为剩余内容建任务，或放弃完成断言。在已初始化的仓库里，手里没有任务的会话同样不是逃生通道：完成断言后的停止被拒绝一次并指向 `harness task new`；断言的证据 id 按项目自己的运行与提交校验（`claims::problems_in_project`），刚用 `harness done` 关闭任务的会话豁免。`harness inbox triage --kind task` 现在要求 `--task <id>`（或 `harness task new --from M-n`，它会关联消息）：没有时退出 1，而不是打印提示后退出 0，且没有关联任务的旧 `task` 记录会作为未处理项留在 `untriaged` 中，像未归类消息一样卡住停止。新的停止计数器 `leftover_blocks` 和 `no_task_blocks` 遵循现有的一次拒绝规则；停滞仍然会终止循环。
- **SELL-06 本地漏斗回放（`experiments/sell-06/`，issue #37）。** 三种带版本的本地 JSON Lines 格式——单条事件（`harness.sell.funnel.event/v1`：campaign 版本、渠道 `x`/`github`/`unknown`、匿名试用 id、时间、`trial_started`、带人类分钟的合格 `task_accepted`、`reused`、带证据引用的 `paid`、`opt_out`）、聚合曝光与关注者（`harness.sell.funnel.impressions/v1`，与单条事件分开存放）以及删除墓碑（`harness.sell.funnel.tombstone/v1`，只存 id 哈希）。`funnel.py`（仅标准库）校验并计算主要指标——在同一 ISO 周（UTC）内开始试用、且截至 `as_of` 其 cohort 已满 7 个完整天的去重用户中，首个合格真实任务在 7 天内被接受的比例——附带分子/分母、样本量、人类分钟（已知/未知分开）、复用与付费证据；未知归因与关注者数单独列出；边界情况处理重复、乱序与多文件输入、缺失字段（退出 1）、零分母（`rate: null`，绝不为 0 %）、未成熟窗口与 campaign 版本。`optout`（用户级：之后的忽略）与 `delete`（原子重写 + 哈希墓碑，迟到的副本无法重入）仅操作本地文件。确定性合成样本（`samples/make_sample.py`：102 位用户，85 位合格，x 12/48 = 25.00 % 对比 github 18/31 = 58.06 %，未知 2/6）展示了两渠道落差；`replay_sell06.sh` 重新生成、校验并报告样本；测试：`experiments/sell-06/test_funnel.py`（16 个测试）与 `rust/tests/sell06.rs`。仅离线；未改动 Rust 产品代码。
- **SELL-05 定位、市场教育与一次限时试用（`experiments/sell-05/`，issue #36）。** 同一受众（在并行工作树里运行 2–4 个编程 Agent 的技术负责人）的两种表达变体：A 教读者计算并行 Agent 的协作成本，B 展示如何定位验证等待（共享席位、外部锁、闸门耗时）。各有首页 hero、GitHub 描述、README 首段、Changelog 条目和 X 草稿（≤280 字符），全部指向同一个可复现的试用动作：`sh experiments/sell-05/try.sh` -> 最后一行 `sell05-try-ok`（构建 → 按 #9/#18 放大席位争用 → 两条并发黄金通道且无残留席位根；所有写入都在临时目录；失败保留日志并打印 `rm -rf <scratch>`；14 核 macOS 机器上热态约 15.65 秒 / 冷态 29.02 秒，n=1）。文案中的每个性能数字都绑定到 harness 0.2.0、一个提交以及 `claims.json` 里的证据 id 或记录在案的无 id 理由；假设带可证伪条件，未绑定的数字会被 `test_materials.py` 拒绝。定位 v1（受众、每个变体一句要记住的话、复述测试方法）在 `positioning.json` 和 `restatement-test.md` 中；`.github/PULL_REQUEST_TEMPLATE.md` 新增「谁受益」和「如何验证」两行，纯内部改动可跳过。测试：`experiments/sell-05/test_materials.py`（125 项检查，含反例）与 `rust/tests/sell05.rs`。仅素材：未发布、未联系客户、无遥测；未改动 Rust 产品代码。
- **SELL-04 Seller 工作流样例（`experiments/sell-04/`，issue #35）。** 带版本的机会记录（`harness.sell.opportunity/v1`）把一个 `opportunity_id` 关联到受众、问题来源、假设、负责人、预算、实验、任务、证据、试用结果、验证与决定；仅标准库的校验器（`validate_opportunity.py`）执行工作流规则：缺来源退回调查，没有记录在案的证据却给出效果断言或「已通过验证」会被阻塞，未授权机会停留在草稿，技术 / 用户 / 付费验证分开记录（模拟试用永不算作用户验证），内部重构可跳过市场步骤。`replay_sell04.sh` 在临时 `HARNESS_HOME` 中用现有的 `task`、`checkpoint`、`handoff`、`prove`、`ask` 和 `done` 命令复现 #9 → #18 → 演示草稿 → 模拟试用 → 下一个任务；第二次运行从交接恢复，不产生重复任务或证据。seller-workflow 组织 pack 是 `experiments/sell-04/pack/` 下的普通文件（在临时 site 中通过 `[packs]`/`[domains]` 绑定，在简报中点名）；未改动 Rust 产品代码。测试：`experiments/sell-04/test_validator.py`（19 个测试）与 `rust/tests/sell04.rs`。
- **带对账的轮次 token 与成本预算（A3 记账，Refs #17）。** `harness economics round --id <id> --tokens <n> --cost <usd>` 启动有上限的实验轮（50 % RSI、10 % Storyteller & Seller、40 % Organization & Ecosystem）；`--uncapped` 启动仅回放的轮次。`harness economics reserve` 在模型调用前预留 token 与成本上界，并在超上限或超会话份额、模型没有价格、调用已被预留或结算、用量未知，或轮次仅回放时拒绝（退出 2）；预留保存在 `calls.jsonl` 中，重启后也无法越过上限派发。`harness economics settle` 记录 run、candidate、mainline、模型、输入/输出/缓存 token 与定价版本，把重试和重复事件 id 去重为一次计费（取较大值），把厂商计费的实际成本与估算成本分开，把未知用量结算为未知——单独列出、继续占用上界、绝不为零——直到迟到的用量事件补全它，或 `harness economics void` 将其核销；`harness economics release` 归还未使用的预留。`harness economics reconcile` 报告去重发现、实际对比估算成本、50/10/40 分配、未知调用、每次交付的成本与每次有效交付的成本，以及零交付情况；`--offline --events <file|json|->` 只读回放原始事件。四项奖励指标与 `economics score` 不变。
- **Owner map 门禁（M4）。** `.harness/project.toml` 可以声明 `[[owners.area]]`（`owner`、`path` glob）。触及两个及以上 owner 的改动会在完成标准中增加 `owners` 项：交接必须带有 `## Owner map` 小节，逐项写出触及的 owner（`behavior | owner | consumers | decider | evidence`），否则任务无法关闭。没有声明区域的项目什么都不会被问；`[dod] disable = ["owners"]` 可关闭它。`[dod] disable` 现在统一作用于每个通用项（包括 `pushed@api` 这样的按仓库判定），不再只是项目检查。
- **ORG-01 实验：从一个输入协议用模型生成 Org Pack 草稿（`experiments/org-01/`）。** 一个协议（`harness.org-config/v1`：目标、人员、数据范围、预算、审批要求、行业约束）喂给两份样例输入——本仓库的研发团队和一家虚构的客服公司——一次无头模型调用各写出一份 Org Pack 草稿。草稿在席位（2 对 3）、职责、验收与升级上各不相同，复用已有席位并说明理由，把每个冲突列为开放问题，并保持为草稿（`approved: false`、`in_force: false`、`rev = "draft"`）。`validate_pack.py` 和新的集成测试 `rust/tests/org_packs.rs` 按 `docs/org-layers.zh-CN.md` 的 MECE 规则约束 manifest、正文、绑定和拟议的 site pin；`protocol/review-approval.md` 给出评审与审批步骤；`sample-task/` 记录了一位 worker 按草稿工作（首次可用 42.8 秒、1 次人工编辑、10/10 交付检查）。未新增 CLI 命令。
- **RSI 源码候选（schema `harness.rsi.candidate/v1`）。** 提交在独立 git 工作树中的代码改动进入评审时带有 manifest，绑定 `base_sha`、`candidate_sha`、`diff_sha256`、假设、证据、`allowed_paths`、回滚指令、工作树，以及在 base 提交上的轮次描述符（`harness.rsi.round/v1`）。`harness rsi check` 与 `harness rsi adopt` 拒绝缺失证据、`allowed_paths` 之外的修改文件、基线漂移（base 移动、轮次变化）、任何 `auto_adopt`/`auto_merge` 请求，以及对轮次评分器、权限或预算的修改；它们从不写 base 分支，也从不合并。`harness rsi sample <dir>` 生成自包含的样例候选，`harness rsi pr <dir> [--out PATH]` 写出可评审的 PR 草稿，`harness rsi rollback <dir>` 在分离的临时工作树中演示回滚，并证明 base 树被恢复且 base 分支没有移动。v0 manifest 继续可用。
- **来自历史的回放种子（RSI-001）。** `harness rsi seeds` 验证 `rsi/` 下的种子目录（面向生成器的卡片在 `rsi/seeds/`，隐藏验收脚本和参考元数据在 `rsi/hidden/`，拆分与分组在 `rsi/manifest.json`，筛除候选与缺口在 `rsi/gaps.json`），打印拆分、分组与缺口，用 `--blind <dir>` 写出盲生成器包（不透明 id、起始 SHA、任务、环境——拒绝任何参考修复、哈希、隐藏断言或私有日志），并可用 `--verify` 在临时工作树中检出每个种子的起始与修复提交，分别构建二进制，要求隐藏验收在起始树上失败、在修复树上通过。首批：来自 #7、#10 和 #12 的 3 个问题组共 4 个种子（3 个探索、1 个 holdout 变体）；流水线已验证，不作泛化声明。见 [`rsi/README.md`](rsi/README.md) 与 [`docs/rsi-adapter.zh-CN.md`](docs/rsi-adapter.zh-CN.md)。
- **单机上的多工程师协作（P7 基础）。** `harness board --team` 只读显示本机所有工程师及其未关闭任务。`harness task transfer <id> --to <engineer>` 把未关闭任务的记录（任务、交接、请示）移到接收方工程师的主目录；owner 改变，迁移记入历史。`harness ask send --channel engineer --to <engineer>` 把草稿请示投递到另一位工程师的邮箱；接收方在 `harness brief` 中看到它，并用 `harness ask reply <id> "<what was done>"` 回复，回复会写回提问方的邮箱。`harness evidence show` 在本机某工程师没有某条证据时按 id 读取同伴的记录，说明属于谁，且不写任何东西。另一位工程师的权限与记忆仍永不被触碰。
- **任务层级（P5–P9）。** `harness task new --layer <name|P5–P9>` 与 `harness task edit --layer` 记录能够负责修复的最低责任层（`task`、`module`、`system`、`cross_org`、`platform`）；空层级不会写入记录。显示在 `harness task show`、会话简报和交接的托管区块中。
- **层级记分板（P8 评估）。** `harness economics score --layer <name|P5–P9>` 只读地为本机所有工程师在该责任层上的每个任务打分，以整层为单位持有四项奖励指标——即经济学页所称的 `R_layer` 单位。
- **组织技术形态**（`docs/org.zh-CN.md`）：创始人论点、负责人与 token 席位、对象、状态、控制循环，以及诚实的缺口。工作品牌 **org**。在安装名迁移之前，命令行保持 `harness`。
- **CC Switch 生态清单。** `harness integrate --list` 现在点名 CC Switch 管理的全部 19 个工具。缺失的工具是 `contract` 或 `experimental`；Claude Desktop 是 `coexist`。没有现场闸门，不升到 `enforced`。能力矩阵：`docs/ecosystem-capability-matrix.zh-CN.md`。
- **创始人愿景。** 两份 README 都把今天随附的工程席位与更长远的任务连接起来：做出来、找到客户、卖出去、持续改进。
- **dsh 集成说明**现在点名 skills 根、无头 JSON 和官方 hook 桥。在 2026-12-20 的探测之后级别保持 `contract`。
- **Orca 共存说明**记录了一次面板探测：harness 会话状态保存了 Orca 面板键；Claude 设置已同时持有两套 hook。
- **临时测试主目录会清除 Agent 标记。** `CURSOR_AGENT` 等标记不再从启动 `cargo test` 的 shell 泄漏到 `integrate --remove` 检查中。

### Changed

- **README。** 两份 README 都铺陈了三层叙事（愿景、承诺、机制）、注意力对比 token 的论点（Verified Value per Human Attention Hour）、独立验证、上游/下游 Seller 闭环、按约束塑造的组织设计，以及 0.2 已交付内容（带安装与首页的六十秒上手）与仍在路线图上的内容之间的清晰边界。接入细节移到工程接入指南中。
- **最终消息的形态在每次停止时检查，而不是只检查一次。** 不是金字塔的消息无论重复多少次都会被退回；出路是停滞规则，而不是第二次免费放行。结论之下的段落最多可容纳三个结论的篇幅，所以每一层自成一个段落；列表、表格和引用留给总预算。新工程师无需配置就得到严格限制：结论 200、每层 600、五个加粗要点（原为 240 和七个）。每个会话加载的约定和 skill 用平实的话陈述规则：一句话说结果，一层一层来，没有解释不出现内部名称。

### Fixed

- **共享任务写入保留两边会话的修改（Refs #9，写入安全切片）。** 保存 `task.json` 时先锁住记录，再把本次修改合并进磁盘上的内容，因此两个会话读到同一任务后改了不同字段时，不会再丢掉其中一边。同一 checkout 的 focus 写入使用同一把咨询锁。journal 追加仍不加锁：并发追加测试里每一行都完整可读。本变更不含 gate 槽；`harness verify` 在不同 checkout 之间仍默认并行。
- **按仓库是否采用与按会话限定 hook、收件箱过滤、捕获 `AskUserQuestion`，以及 `stop_hook_active`（Fixes #64）。**
  - 没有 `.harness/project.toml` 的目录不再收到任务/完成标准/时钟注入或停止闸门拒绝（`session-start` 最多打印一行提示；`prompt`、`stop`、`pre-compact` 和 `session-end` 保持不打扰），与 `CLAUDE.md` 和 `harness brief` 一致。
  - 任务在会话中创建或聚焦时记录认领会话（`Task::session`，来自 `HARNESS_SESSION`）；hook 只注入或按住与当前检出/根及会话匹配的任务（或该检出中未被认领的任务）。`harness task detach [task] [--session <id>]` 提供会话内的退出方式，不改变全局任务状态。
  - `inbox::strip_system_reminders` 在记录前剥离 `<system-reminder>…</system-reminder>` 块，使子 Agent 报告与后台通知永远不会被记成人的消息，混合提示只保留人的话。
  - `post-tool` 把 `AskUserQuestion` / `AskQuestion` 的回答记入收件箱（`source = "ask-user-question"`），使问答对话框中的回答可以被归类（包括 `--kind stop`）。
  - `stop` 尊重 Claude Code 的 `stop_hook_active: true` 标志并放行，而不是无限循环。
- **两次并发的 `make verify` 不再互相破坏。** 黄金语料曾在固定席位（`/tmp/harness-golden/<case>`）回放每个用例，并在用例之间删除重拷，导致另一个工作树的第二次回放破坏第一次：用例损坏、错误的失败和泄漏的 `/tmp` 目录。现在每次回放把每个用例放在私有临时根（`$TMPDIR/harness-golden-<pid>-<seq>/<case>`）下，World 只移除自己的根，下一次回放清扫 pid 已消失的根。证据 id、提交和退出码仍绑定各自的运行。在 `experiments/rsi-006/` 中复现并测量（Refs #18）。
- **`integrate` 不再通过符号链接改写被跟踪的文件。** 当 `AGENTS.md -> docs/agent-guidance/ENTRY.md` 且两者都在 git 里时，contract 块会落进项目自己的被跟踪文档，弄脏工作树，并可能破坏仓库自己的闸门。`InstructionBlock` 现在用 `git ls-files --error-unmatch` 检查符号链接的目标并拒绝写入；`--dry-run` 会说明它将留下哪个被跟踪文件不动，`doctor` 会把这个障碍报出来，而不是让人重跑 `integrate`。普通的被跟踪文件，或指向未被跟踪文件的符号链接，仍照旧写入。
- **macOS 通知示例不再丢失通知。** `examples/notify-desktop.sh` 和 `docs/configuration.zh-CN.md` 中的一行示例通过 `system attribute` 从环境读取标题，而 osascript 对某些文本会以 -1700 错误失败（以「授权访问」结尾的标题），所以通知从未显示。两者现在把标题和正文作为参数传入。
- **ZCode 不再被误报为过期。** ZCode hook 把超时保存在 `timeoutMs` 中；接线状态曾拿它与其他工具使用的 `timeout` 比较，导致 `harness integrate zcode` 每次运行都重写文件，`harness doctor` 一直报告该工具过期。`examples/policy-reinforcement.patch` 为现有的 `policy.toml` 添加部署脚本绊线和 `tweets` 匹配。
- 默认会话简报优先保留待审批编号。两种版式都会明确提示遗漏的编号数量，并指向 `harness auth list`（#87）。

## [0.2.0] - 2026-12-19

### Added

- **`install.sh` 安装二进制。** 为机器下载对应发行版（macOS 的 Apple Silicon 和 Intel，Linux 的 x86_64 和 arm64）并校验和；有 Rust 工具链（1.85 或更高）时改为从源码构建——从检出，或经由同一条一行命令加 `--source`。它不询问任何问题，所以 Agent 可以运行它。`--agents` 指定要接入的 Agent 工具；`--version`、`--release` 和 `--in-place` 指定二进制来源。`tests/installer.sh` 真实运行它。
- **发布**：`.github/workflows/release.yml` 为每个 `v*` 标签构建四个二进制和 `SHA256SUMS`。
- `harness --help` 列出每个顶层命令：`ask`、`bootstrap`、`tool`、`economics` 和 `evolve` 此前在总览中缺失。
- `HARNESS_APPLICATIONS`：查找应用包的位置（默认 `/Applications`）。
- `HARNESS_BIN`：当二进制既不在安装脚本放置的位置也不在 `PATH` 上时，Agent 插件启动器去哪里找它。
- 集成全景与 RSI 适配器草案（`docs/integrations-landscape.zh-CN.md`、`docs/rsi-adapter.zh-CN.md`）：MECE 平面、借用清单、同类 harness 共存规则、仅证据的 RSI 提交（`rust/src/rsi.rs`）。
- Gemini CLI、OpenCode 和 GitHub Copilot 的试验性 integrate 条目（在借用 hook 适配器接入前仅安装 skill）。
- LoopX 版本矩阵（`loopx::SUPPORTED`）和可选的只读 `status_pull`。
- OpenViking 通过 PATH 上的 `curl` 使用 `https://`（普通 `http://` 不变）。
- Mem0 保留为试验性 `[memory] backend`（未实现前明确拒绝）。
- Poteto CLI：`rsi check|adopt`、`loopx status` / `version-ok`。
- `adapter_wire`：通过 agent-hooks 或 agentseam 接入 Gemini/OpenCode/Copilot → `harness hook auto`。
- 用于 agent-hooks 生命周期事件的 `hooks::normalize_borrowed_payload`。
- `rsi::adopt` 把 `check:*` 路由到 `correct`，其他目标路由到 owner 决策请示。
- LoopX / OpenViking 位于 `bridge/` 下（保留 crate 根重导出）。
- workspace crate `harness-bridge`：抽离 LoopX 版本矩阵 + OpenViking HTTP/HTTPS 传输。
- `harness-bridge::loopx_protocol`：todo add/show 的 argv 构造器、响应解析器、验证命令引号处理、仓库身份解析（绑定/推送状态留在 `src/bridge/loopx.rs`）。
- `harness-bridge::decode_response`：与桥共享的 OpenViking 信封解包。
- 每次推送和拉取请求都跑 CI：Linux 上的 `make verify`，以及带源码构建的安装脚本测试；仓库公开后 macOS 也跑。
- `harness auth approve --always` 以及聊天里的 `approve R-… always`；`harness auth grant --like R-…`。
- 绊线 `publish.release`（非草稿的 `gh release create`）；`git push --mirror` 和 `+branch` refspec。
- `[auth] protected_branches`、`chat_approval`、`channels`；`[stop] advance_queue`；规则键 `detect`、`standing`、`target`、`target_input`。
- `harness doctor` 报告无法读取的批准记录、在所有项目都生效的授权、损坏的任务记录，以及有争议的项目契约。

### Changed

- **Python 退出产品。** `make verify` 变成 `cargo test --workspace --all-targets --no-fail-fast`（每一部分都会运行，不受其他部分结果影响），安装脚本安装二进制，插件的 `bin/harness` 启动它。二进制取代的 Python 实现原样保留在 `legacy/` 下作为对照参考；没有东西构建、测试或安装它。二进制随附的文本从 `rust/data/` 编译进来。
- **文档在 Rust 中受测**（`rust/tests/docs.rs`）：它点名的每条 `harness …` 都存在于二进制命令行（`rust/command-line.txt`，由语法生成）且选项匹配，链接能解析，没有机器路径和个人邮箱随附，每个会话加载的内容在预算之内，示例能加载。
- **黄金语料无需先录制就能回放。** 因产品有意改动而不同的用例，以二进制打印的内容作为新录制（`HARNESS_GOLDEN_ACCEPT=<case id>`），席位固定查找应用包的位置（`HARNESS_APPLICATIONS`），使回放在每台机器上说同样的话。
- **skill 是二进制写出的文件。** `<tool>/skills/harness/SKILL.md` 保存编译进二进制的 skill，并以 harness 的标记结尾，所以下一个 harness 会替换它，别人写的文件永不被触碰。它曾经是指向构建二进制的检出的链接：一个在别的机器上不存在的路径，导致安装后的 `harness integrate` 没有接入 skill，`harness doctor` 一直说「未接入」。
- **Claude Code 插件的 `bin/harness` 是启动器。** 它找到已安装的二进制——`HARNESS_BIN`，然后是安装脚本的位置，然后是 `PATH`——没有时默认放行，在 stderr 上打一行。
- **Rust 是产品。** 黄金 fixture 是回归捕获，不是要对齐的真理。见 `rust/PORTING.md`。
- **绊线按 shell 执行命令行的方式读取** ——拆分简单命令，看进 `bash -c`、`$(…)`、`ssh host '…'`、`xargs` 和 `find -exec`——而不是匹配文本。`cd`、`sudo` 或某个选项背后的 `npm publish` 会询问；提交消息里的词不会。七条规则是检测器（`detect = "…"`）：推送重写哪些分支、`DROP` 发向哪里、递归删除触及哪里。
- **一行触发的每条绊线都计入。** 针对其中一条的长期授权不再让该行其余部分通过；只问一个问题，并点名全部。
- **靠计数产生的长期授权是窄的**：同一目录下的同一条命令，或对于消息，同一个收件人。规则用 `standing = "target"` 或 `"rule"` 放宽；人写的授权（`harness auth grant <scenario> --scope <label>`）覆盖该标签。更早版本靠计数产生的授权不再匹配任何东西：撤销它们，下次出现时重新询问。
- **项目是它所在位置的仓库。** 授权与批准跟随检出及其工作树，而不是 `project.toml` 里的名字；任何已采用仓库之外是一个独立的地方，绝不是「到处」。
- **人的命令拒绝 Agent 的 shell，无论是否终端**（退出码 4）：`auth approve|deny|grant|revoke`、`auth policy --edit`、`setup --force`、`integrate --remove`、`init --accept`。当命令被交给 `script`、`expect`、`tmux`、`at`、解析器等时闸门也会拒绝。转发决定的聊天桥必须列在 `[auth] channels` 下。
- **聊天中的批准是单独的一条消息**，在提出请求的项目里，在有人正在输入的会话里。「approve R-… 然后部署」会被报告为不算数。
- **放下任务必须有人发话**：`task pause`、`task cancel` 以及用 `task focus` 切换走，需要人的终端或 `--from <message id>`；系统向人展示被当作其授权的内容（通知事件 `parked`），人也可以重新拿起已取消的任务。
- **放松 `.harness/project.toml` 需要人同意**：修改 `verify`、移除检查或绊线、关闭通用项都是 `owner-decision` 请求，在获批准之前已接受的条款继续生效。`harness init --accept` 按文件现状接受。
- `harness auth check` 把单个参数当作整条命令行。

### Removed

- `HARNESS_PYTHON` 和 `HARNESS_FORCE_MINITOML`：不再有任何解释器。

### Fixed

- **Key 的渠道点名它所答复的聊天。** Key 宿主保留工作区消息给网页，除非消息点名它针对的聊天，所以在回合之外提出的批准请求从未到达 IM 聊天。该渠道在 `HAPPYCLAW_CHAT_JID` 中传入聊天。
- **不属于任何项目的请求可以从任何聊天答复。** 从一个不带项目文件的仓库声明时，它在项目中的对话里被拒绝——「不属于任何项目，也不属于这个项目」——尽管那里的人只有那个聊天。
- 在 Python 3.15 下（其 `tomllib` 读取 TOML 1.1），harness 仍然拒绝 TOML 1.1 新增的内容（内联表末尾逗号或换行、`\x` 和 `\e` 转义、不带秒的时间）：一个工程师机器上能读的项目文件在其他机器上也能读。
- 授权闸门崩溃不再放行内置绊线；停止闸门崩溃不再放 Agent 走。无法读取的批准记录拒绝需要批准的操作，而不是允许它。
- 无法读取的项目文件或任务记录是拒绝停止的理由，而不是放行的理由。
- 只有本会话的消息才能形成停止；未阻塞的任务排在手头任务之后。
- `harness dod rm` 把被移除的项及其理由保留在记录中，关闭报告会列出它；`--dod "text :: command"` 是错误并指向 `--check`；通用项不能为单个任务移除。
- 失败的 `pushed` 项说明哪条 `git push` 能修复它；`harness verify` 不再重复第一行。
- `harness` 拒绝解除接线时，`install.sh --uninstall` 不删除任何东西。
- 从解压归档运行的 `install.sh` 通过复制文件完成安装，而不是在 `git clone` 中失败；更新的归档、检出或一行安装会取代该副本。
- 代码在安装目录旁边获取并整体移入：失败的克隆或复制会让已安装的东西保持原样，背后不留半截。
- Linux 上进程租约读取 `/proc`：不再需要能打印启动时间的 `ps`（精简容器没有；BusyBox 的不能）。
- Linux 截断到十五个字符的终端名（`gnome-terminal-server`）不再被当作 Agent 工具。
- `integrate --remove` 逐字节还原每个文件（含权限），并移除 harness 创建的东西。
- harness 无法读写的文件会被点名并原样保留；其工具要么整体接入，要么完全不接入。
- 一个这样的文件不再阻止其他工具；`integrate` 以 1 退出并说明留下了多少文件。
- 不是 harness 创建的 `skills/harness` 原样不动。
- harness 加入 `CLAUDE.md` 的 `@AGENTS.md` import 位于其标记之间；项目自己的永不被触碰。
- `--scope local` 在 git 中排除 `.claude/settings.local.json`，使完成标准项 `committed` 可以通过。
- hook 用绝对路径点名本检出的启动器；`doctor` 的「过期」不再依赖 PATH。
- 在 Python 3.9 以下，启动器移到已记录或更新的一个；死掉的 hook 写入日志。
- `doctor` 检查启动器在空 PATH 下能否启动、把插件算作接线，并点名缺失的部件。
- `integrate --remove --dry-run` 说明将被移除什么。
- `harness init` 拒绝工程师主目录，工程师主目录也绝不被当作项目。
- `install.sh --uninstall` 通过其 `.install` 凭据找到安装；不需要 `--dir`/`--bin`。
- `install.sh` 可作为 `sh install.sh` 运行，被管道输入时打印 `--help`，并在报告接线失败前完成。
- 文档：同一操作系统用户下的第二位工程师在其 Agent 工具启动处设置 `HARNESS_HOME`。

## [0.1.0]

首个发布：工程师内核。

### Added

- **工程师与项目。** `harness setup` 在独立主目录中创建工程师（身份、策略、记忆）；`harness init` 采用仓库并找到其验证命令。
- **带完成标准的任务。** 按紧急 × 重要的优先级、截止时间、一次只做一件手头任务的队列；通用项、项目项和任务项由命令、证明或豁免判定；结果按工作树缓存；`harness done` 只在全部通过时关闭，并记录提交与证据。
- **停止闸门。** 安装了 hook 时，带着未完成项结束回合会被拒绝；无进展的重复停止以 `stalled` 和通知结束。
- **授权。** 不可撤销操作的六个场景，二十一条内置绊线，人在聊天或终端答复的请求，连续三次批准后的长期授权，用于调整一切的策略文件，以及用于不再需要的问题的 `harness auth withdraw`。
- **证据。** `harness verify` 和 `harness prove` 记录命令、输出、退出码和提交；至少保留 90 天。
- **时钟。** 时间模式（blitz、sprint、standard、deep）改变并行度、验证深度和等待批准的时长；每条消息上都带时间。
- **交接。** 随代码提交的每任务文档，带可移植性检查。
- **前台。** 人的每条消息都被记录并归类。
- **模型分层。** 角色映射到层级，层级映射到任意 Agent CLI 和模型；用 `harness delegate` 派发工单；用 `harness drive` 把无头 Agent 按在任务上。
- **记忆与教训。** 每位工程师的长期记忆；重复出现的教训变成检查。
- **租约与回收。** `harness lease` 与 `harness gc`。
- **报告。** 面向八种受众的结论先行骨架，以及一个 lint。
- **方法。** 十五本手册和六个模板。
- **集成。** Claude Code（hook、skill、插件）、Codex CLI、ZCode、Qoder、MiniMax Code、dsh 及任何读取 `AGENTS.md` 的工具；通往 LoopX 和 OpenViking 的桥；与 Orca 和 CC Switch 共存；Key 渠道。
- **一条命令安装与卸载**（`install.sh`），以及 `harness doctor`。

[Unreleased]: https://github.com/Danceiny/harness/compare/v0.2.32...HEAD
[0.2.32]: https://github.com/Danceiny/harness/compare/v0.2.31...v0.2.32
[0.2.31]: https://github.com/Danceiny/harness/compare/v0.2.30...v0.2.31
[0.2.30]: https://github.com/Danceiny/harness/compare/v0.2.29...v0.2.30
[0.2.29]: https://github.com/Danceiny/harness/compare/v0.2.28...v0.2.29
[0.2.28]: https://github.com/Danceiny/harness/compare/v0.2.27...v0.2.28
[0.2.27]: https://github.com/Danceiny/harness/compare/v0.2.26...v0.2.27
[0.2.26]: https://github.com/Danceiny/harness/compare/v0.2.25...v0.2.26
[0.2.25]: https://github.com/Danceiny/harness/compare/v0.2.24...v0.2.25
[0.2.24]: https://github.com/Danceiny/harness/compare/v0.2.23...v0.2.24
[0.2.23]: https://github.com/Danceiny/harness/compare/v0.2.22...v0.2.23
[0.2.22]: https://github.com/Danceiny/harness/compare/v0.2.21...v0.2.22
[0.2.21]: https://github.com/Danceiny/harness/compare/v0.2.20...v0.2.21
[0.2.20]: https://github.com/Danceiny/harness/compare/v0.2.19...v0.2.20
[0.2.19]: https://github.com/Danceiny/harness/compare/v0.2.18...v0.2.19
[0.2.18]: https://github.com/Danceiny/harness/compare/v0.2.17...v0.2.18
[0.2.17]: https://github.com/Danceiny/harness/compare/v0.2.16...v0.2.17
[0.2.16]: https://github.com/Danceiny/harness/compare/v0.2.15...v0.2.16
[0.2.15]: https://github.com/Danceiny/harness/compare/v0.2.14...v0.2.15
[0.2.14]: https://github.com/Danceiny/harness/compare/v0.2.13...v0.2.14
[0.2.13]: https://github.com/Danceiny/harness/compare/v0.2.12...v0.2.13
[0.2.12]: https://github.com/Danceiny/harness/compare/v0.2.11...v0.2.12
[0.2.11]: https://github.com/Danceiny/harness/compare/v0.2.10...v0.2.11
[0.2.10]: https://github.com/Danceiny/harness/compare/v0.2.9...v0.2.10
[0.2.9]: https://github.com/Danceiny/harness/compare/v0.2.8...v0.2.9
[0.2.8]: https://github.com/Danceiny/harness/compare/v0.2.7...v0.2.8
[0.2.7]: https://github.com/Danceiny/harness/compare/v0.2.6...v0.2.7
[0.2.6]: https://github.com/Danceiny/harness/compare/v0.2.5...v0.2.6
[0.2.5]: https://github.com/Danceiny/harness/compare/v0.2.4...v0.2.5
[0.2.4]: https://github.com/Danceiny/harness/compare/v0.2.3...v0.2.4
[0.2.3]: https://github.com/Danceiny/harness/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/Danceiny/harness/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/Danceiny/harness/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/Danceiny/harness/releases/tag/v0.2.0
[0.1.0]: https://github.com/Danceiny/harness/releases/tag/v0.1.0
