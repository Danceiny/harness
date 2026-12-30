# Orca 版 Harness

[English](README.md)

![让 AI 智能体组成工程团队。三只机械臂共同组装一个橙色立方体。](assets/cover.jpg)

## 在侧边栏打开工作台

Orca 插件独立运行，只需本机 Harness CLI。Mac 和 Linux 都可以使用。安装插件后，打开本机工作区，在侧边栏选 **Harness**。

1. 如果缺少 CLI 或现有版本没有团队命令，选 **Harness Tools → Install workbench CLI**。确认后会用 Git 和 Rust 从固定的源码版本构建，只安装到 `~/.local/share/harness/orca/bin`，保留全局 CLI 和 Agent 配置。回到 **Harness** 点刷新。
2. 先看个人待办，或点「记一件事」。从「进展」展开项目、交付和依据，用 Compact 接续工作。「团队」可以认领事项和发布黑板公告。手机配对与常驻手机服务只在原生应用中提供。
3. 插件沿用 CLI 的身份和权限。首次写入时按提示登记本机操作通道。CLI 把本机图形客户端的通道叫作 `desktop`。仅在信任同一系统账户下的本机程序时登记。

插件的受信任 Node 工作进程直接调用 Orca 主机的 CLI。语言和阅读偏好保存在插件存储区。切换工作区前请保存草稿。切换到 SSH 工作区不会将本机工作台复制到远端。**Harness Tools** 的终端操作会在所选工作区执行，安装工作台 CLI 时请确认选中的是本机。

### 在首页做决定

首页汇总各项目待决事项，其次展示交付风险。对能匹配任务和 PR 编号的明确合并请求，面板通过本机 Git 和 GitHub CLI 只读核实。已合并的请求从首页撤下，状态未知时列为「待核实」。

第一个业务选项是模型建议。选择方案只记录意图。任务所属的模型会话领取后仍须检查原有权限，并记录目标系统的实际结果。可在「决策历史」区分接收、领取和执行回执。参阅[身份与执行配置](../docs/configuration.zh-CN.md#orca-业务决策)。旧 CLI 仍可查看已有审批。

在仓库根目录运行 `node orca/management-trial.mjs`，请未参与设计且没看过样本的人在同一台机器打开打印出的本地网址。开始计时后，每行原样填写一个需要决定的问题，提交后保存评分 JSON、提交版本和参与者角色。演练使用模拟数据和模拟执行端。按 Ctrl+C 停止服务。

### 更新插件

在 **Harness Tools** 查看插件版本，点 **Check for updates** 检查新版或点 **Update plugin** 立即更新。请先保存草稿，更新可能使面板重载。重新打开 Tools 即可核对版本。工作台 CLI、全局 CLI 和其他插件保持原样。

默认开启自动更新。Orca 会停止空闲的工作进程，插件收不到可靠的退出通知。Harness 在插件存储中记录本机运行标识。退出并重开 Orca 后，插件首次激活时检查并安装更新。关闭面板或只重启工作进程不会触发更新。点 **Stop updates on Orca restart** 可关闭自动更新。

社区目录安装会检查 GitHub 上公开的 Orca 社区状态文件。从文件夹安装时需保留原目录，并将其内容更新至新版。Git 安装遵循 Orca 的标签、分支或固定提交规则，宿主不提供单独的 Git 更新预览。权限变化需你在 Orca 设置中审阅。检查失败可点 **Update plugin** 重试。开发目录不会更新安装副本。

### 任务治理

在「任务治理」中启用本地索引，按批扫描本机项目。可以按项目筛选整理记录，核对原任务和来源版本，撤销一项操作及依赖它的记录。上下文压缩和蒸馏出的知识分开显示。「证据保留」提供保护与到期统计，预览不会删除文件。

「历史待办」来自过往会话。核对请求原文和来源后，选择「转入任务」。确认后，任务进入原项目的队列，不会自动派工。

此视图需要支持 `harness govern overview --json` 的 CLI。使用旧版时，选择 **Harness Tools → Install workbench CLI** 并刷新。

### 从源码安装

从当前源码安装时，在仓库根目录运行以下命令，按提示检查权限后确认。

```sh
stage=$(mktemp -d)
sh orca/package.sh "$stage/harness"
orca plugin install "$stage/harness"
```

## 点两次，只扣一次款吗？

打开 **Harness Tools → Run the double-charge demo**，确认临时运行。如果安装的版本没有这个按钮，在装有 Git 的 macOS 或 Linux 上，从仓库根目录执行以下命令。

```sh
sh orca/handoff.sh --try
```

[脚本](handoff.sh)优先使用现有 CLI。如果没有安装，`--try` 允许临时下载 v0.2.3，并核对安装程序和压缩包的校验和。去掉这个选项即可保持离线。回放使用一次性的工作副本和独立的主目录，不修改智能体配置，也不调用模型或支付 API。

| 检查项 | 交接前 | 交接后 | 预期 |
| --- | ---: | ---: | ---: |
| 点一次 | 1 | 1 | 1 |
| 同一订单点两次 | **2** | **1** | 1 |
| 两笔不同订单 | 2 | 2 | 2 |

**检验结论。** 单次支付正常，重试却会出错。第一次会话记录失败的检查，并建议暂缓上线。

**复用经验。** 第二次会话找回交接记录和失败证据的 ID，修改测试样例，按订单去重计数，再运行同一项测试。两次会话都由脚本驱动，CLI 在你的机器上生成证据。

**提请决策。** 问现场观众：“现在能上线了吗？”顺序重试已通过，并发请求仍未测试。接手的工程师知道在申请批准前还要检查什么。

## 用自己的智能体试一试

1. 在已初始化的工作副本中，告诉第一个智能体：“用 `harness prove` 记录最小失败用例。留下检查点，写明下一项检查。先停下来，不要改文件。”
2. 在同一工作副本中切换智能体，沿用同一个工程师主目录。选择 **Review handoff & evidence**，问它：“哪条结论被推翻了？给出证据 ID 和一个还没测的场景。”对照终端核实回答。
3. 修复后，请第二个智能体重新运行原来的检查。把回归测试保留在仓库中，数数自己一共重复了几次目标。

这就是[团队原则](../docs/principles.zh-CN.md)在评审中的应用。本练习使用 Harness Tools 打开终端。

## 安装与启动

1. 在 Orca 1.4.248 或更高版本的 Community Plugins 中安装 Danceiny 发布的 **Harness**。如果使用本地工作副本，请按上文的步骤打包安装。检查受信任的工作进程、工作区和终端权限。在支持的环境中，工作进程通过工作区写权限将焦点切换到新终端。
2. 在配有 POSIX shell 的可信 macOS 或 Linux 工作区中打开 **Harness Tools**。选择 **Install full release**（需要 curl、tar 和 SHA-256 工具）或 **Build from source**（需要 Git 和 Rust 1.85 及以上版本）。两者均使用插件的发布标签。确认前先核对目标主机，使用 SSH 时也一样。如果已安装，选择 **Check installation**。
3. 在新开的 Harness 终端查看实际结果。如果终端留在后台，打开对应标签页。重复请求安装会回到同一标签页。安装失败时先关闭它再重试。安装程序会安装命令、创建工程师，并为当前系统用户跨项目接入检测到的智能体工具。把 `~/.local/bin` 加入 PATH，重启智能体，用 `/hooks` 检查 Codex 钩子。
4. 在每个工作区根目录选择一次 **Initialize project**，检查生成的文件。**Open full CLI** 展示全部命令。**Resume work** 在新终端运行 `harness brief --resume`，显示当前任务、上一次检查及其证据 ID、最新交接记录和下一步。在检查点中写入“Next: …”或“下一步…”可留下具体行动。旧版 CLI 会显示交接记录并提醒更新。

在临时工作副本中试试[第一幕](../README.zh-CN.md#第一幕)。切换智能体，看看能否直接接着做，无需重述目标。如果上下文缺失或安装有问题，请在 GitHub 上提 issue，勿附私人日志。插件不收集遥测数据。

Harness Tools 在新终端中执行固定命令，不读取输出。移除插件后，CLI 和项目历史都会保留。要移除默认安装及智能体集成，请亲自在目标主机的终端中执行 `sh "$HOME/.local/share/harness/install.sh" --uninstall`。

## 从仓库根目录发布

用 `node --test orca/standalone.test.mjs` 验证独立插件包。测试在临时账户中记录任务和检查点，重启后读取 Compact 和交接，再验证撤销、历史待办转入和保留预览。

统一使用一个标签，版本号须与 Cargo 包、两个插件清单和 `orca/src/version.ts` 一致。install.sh 改动后，更新 `orca/src/commands.ts` 中的安装程序摘要。将 rust/data/skill 下的技能以普通文件的形式同步到 skills/harness。分发测试会检查这些条件。不要将实验生成的二进制文件提交到 Git。

在通过评审的完整源码上运行 `make verify`，然后依次运行 `orca plugin types .`、`npx -p typescript@5.9.3 tsc -p orca`、`orca plugin check .`、`sh orca/test.sh`、`sh tests/orca-install.sh` 和 `sh tests/orca-release-tree.sh`。Orca 测试运行器与 Claude Code 测试套件相互隔离。

Orca 会统计标签对应的整棵文件树，包括目录。以 main 上通过评审的提交为父提交，创建用于打发布标签的子提交。只有实验样例和 Android 应用留在 main 上，因为 Orca 拒绝包含图片以外二进制文件的版本，而应用带有 Gradle 的 wrapper jar。从同一个标签构建完整 CLI 和两个插件。打标签前，在通过评审的提交所对应的干净工作副本中运行以下命令。

```sh
set -eu
source_commit=$(git rev-parse HEAD)
tree=$(sh scripts/orca-release-tree.sh "$source_commit")
release=$(git commit-tree "$tree" -p "$source_commit" -m "Prepare release without experiments and the Android app")
dir=$(mktemp -d)
git worktree add --detach "$dir" "$release"
(cd "$dir" && orca plugin release-entry .)
git worktree remove "$dir"
printf 'Tag this release commit %s\n' "$release"
```

随后在 main 上启动 `Release` 工作流，传入通过评审的提交的完整 ID（运行 `gh workflow run release.yml --ref main -f commit=<id>`，或选择 Actions → Release → Run workflow）。工作流会为每个平台构建产物，全部就绪后才会生成相同的子提交、打标签并发布。省略 ID 时只试构建。仍可手动推送标签。

当 GitHub-hosted runner 长时间排队或放弃了 macOS 构建，或者通过评审的提交之后 `main` 改过 workflow 文件（此时工作流自己的令牌推标签会被拒绝：`refusing to allow a GitHub App to create or update workflow ... without workflows permission`），改在本机 Mac 和一台 Linux 主机上构建并发布。`scripts/release-local.sh` 执行与 `what is released` 相同的检查，在本机构建两个 macOS 二进制（arm64 原生、x86_64 交叉编译并在 Rosetta 下启动），通过 ssh 在你指定的主机上构建两个 Linux 二进制（在该主机的 `/tmp` 下建 `release-local.*` 目录；若该主机的 `/tmp` 会被扫描可执行文件或不可写，用 `--linux-dir <dir>` 换一个基目录；结束时只删掉这一个目录），逐项校验后按同样格式打包 `harness-<tag>-<target>.tar.gz`、`.sha256` 和 `SHA256SUMS`，生成同样的发布子提交，用你自己的凭据推标签，并用同样的上一版本说明校验创建 release。需要带命令行工具和 Rosetta 的 macOS、`PATH` 上有 Rust 工具链、已登录的 `gh`，以及一台能 ssh 且可 sudo 安装 `musl-tools gcc-aarch64-linux-gnu` 的 Linux 主机；该主机还需约 4 GB 加每个 cargo 任务 1 GB（`RELEASE_LOCAL_JOBS`，默认 2）的可用内存，因为最后一个 crate 的单个 rustc 在完成前用掉超过 4.3 GB，可用内存（`MemAvailable`）不足时远端脚本会拒绝开始（可用 `RELEASE_LOCAL_MIN_MEMORY_MB` 覆盖）；请用空闲的主机而不是生产主机，在共享主机上把构建放进有内存上限（`MemoryMax`）的 scope 里，内存不足时只会杀掉构建本身。`release.yml` 仍是 CI 路径。

```sh
sh scripts/release-local.sh <commit> --dry-run    # 只检查：标签、目标、已构建的产物
sh scripts/release-local.sh <commit> --no-publish # 构建、校验并打包到 dist/；不推标签、不发 release
sh scripts/release-local.sh <commit> --linux-host <ssh-host>             # 发布
```

在 main 上派发工作流时，如果提交较早且它的 `.github/workflows` 与当前 `main` 不同，`what is released` 现在会直接失败，并提示用 `main` 的最新完整 ID 重新派发或改用这个脚本。`scripts/release-local.sh` 推送的标签会触发 Release 工作流，工作流发现该 release 已存在就不构建任何东西；脚本也会取消那次运行。

发布后约一小时内，在 [Orca 状态文件](https://github.com/stablyai/orca-community-plugins/blob/main/status.json)中查找 `danceiny/harness`。新版本显示 `listed` 表示用户可以获取。若显示 `rejected`，文件会列出原因，Orca 不会另行通知。

标签和发布产物就绪后，在安装了 Node 24 或更高版本和 rustup 的环境中运行 `cd orca && node smoke.mjs && node smoke.mjs --source`。这些测试使用临时主目录。

修改 `orca/handoff.sh` 中的样例后，运行 `node orca/embed-demo.mjs` 更新工作进程使用的副本。将 CLI 加入 PATH 后运行 `node orca/demo-smoke.mjs`，或加上 `--download` 测试临时安装。两种方式都只有测试运行器需要 Node 24 或更高版本。
