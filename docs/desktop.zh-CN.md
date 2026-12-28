# 桌面 app

[English](desktop.md)

## 在 Mac 上安装

预览包需登录 GitHub 下载，链接有效至 2027 年 3 月 28 日。

1. 从苹果菜单  →「关于本机」查看芯片，下载 **[Apple 芯片版](https://github.com/Danceiny/harness/actions/runs/52244663028/artifacts/18028939301)**（M 系列）或 **[Intel 版](https://github.com/Danceiny/harness/actions/runs/52244663028/artifacts/18029494306)**。
2. 解压下载的 ZIP，打开里面的 DMG，把 **Harness** 拖到 **Applications（应用程序）**，然后推出磁盘映像。
3. 按 ⌘ 空格，输入 Harness，按回车打开。还没有任务时，可以点「看一个示例」。

预览版内置 CLI，无需终端或开发工具。

关闭窗口后，点 Dock 图标或从菜单栏重新打开。按 ⌘Q 完全退出。更新时先退出，再拖入新版并选择「替换」。卸载时将应用移到废纸篓，任务记录会保留。

### 首次打开时提示「无法验证开发者」怎么办？

预览版尚未经过 Apple 公证。如果系统提示无法验证开发者，或 Apple 无法检查 Harness 是否包含恶意软件，只有在确认安装包来自上方下载链接且未被篡改时，才继续操作。

1. 关闭提示框。打开苹果菜单  → **系统设置** → **隐私与安全性**。
2. 向下滚动到「安全性」，找到提到 **Harness** 的提示，点 **仍要打开**。
3. 按系统提示验证身份，再点 **打开**。以后通常可以直接双击 Harness。

**找不到「仍要打开」？** 从「应用程序」再打开一次 Harness，然后立即回到「隐私与安全性」查看。公司管理的 Mac 可能限制此操作，请联系管理员。

**如果提示「将损坏你的电脑」「已损坏」或检测到恶意软件，请停止安装。** 这些警告不适用上述步骤。详见 [Apple 官方说明](https://support.apple.com/zh-cn/102445)。

## 日常使用

这个 app 是验收台，跨你的所有项目回答三个问题：

- 什么在等你决定，影响什么，怎么撤销。
- Agent 说做完了，真的吗？每一项都有判定，每次运行都有命令、退出码、输出和提交。
- 下一个 Agent 从哪接着做？最近一次检查点，以及完整交接。

它不启动 Agent，不看 diff，不编辑任何东西，也没有账号。

<details>
<summary>开发者选项：从源码构建</summary>

在 Mac 上安装稳定版 Rust 和 Xcode 命令行工具，在仓库根目录运行 `./apps/desktop/Install.command` 安装到 `~/Applications`，或运行 `./apps/desktop/package-macos.sh` 生成当前架构的 DMG。

需要当前稳定版 Rust，以及本仓库 `main` 的 harness CLI。Debian 或 Ubuntu 先安装 WebView：

```bash
sudo apt-get install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev
```

然后在仓库目录里运行：

```bash
cargo run --release --manifest-path apps/desktop/Cargo.toml
```

app 依次在 `$HARNESS_BIN`、Mac 应用内置的 CLI、安装脚本的位置、`PATH`、`~/.local/bin` 里找 CLI。没有 CLI 也能点**看一个示例**：
一个脚本编排的支付任务，先被拦下，修好，再验收通过。其中的判定和文档由 `apps/desktop/record-demo.py` 录自真实二进制。

</details>

## 显示什么

- **仍然有效的通过才算通过。** 检查之后代码改过，或 git 无法判断时，该项显示"改动前通过"，不算通过。豁免项从不显示为
  绿色。
- **决定。** 每条请求把 harness 自己查到的和 Agent 说的（没有核实）分开显示。[开启之后](#开启按钮)直接点**批准一次**或**拒绝**。开启之前，app 只复制语句，由你作为单独一条消息发给
  Agent。
- **菜单栏。** 数字是等你处理的件数：请求和已停下的任务。没有就不显示数字。
- **出错时。** CLI 缺失、过旧，或记录无法读取，都会直接说明。最近一次读到的看板仍留在屏幕上，并注明是旧的。

它只通过 [JSON 命令](cli.zh-CN.md#供其他程序读取的-json)读取，不直接读文件。它向 harness 传达的只有你对请求的答复。窗口获得焦点时
会重新读取，其余时间约每 15 秒一次；读取较慢时间隔更长。在 macOS 上关闭窗口后菜单栏图标仍在；在 Linux 上关闭窗口即退出。

## 开启按钮

在你自己的终端运行一次，不要让 Agent 代劳：

仅安装了 DMG 时，把下面命令开头的 `harness` 换成 `/Applications/Harness.app/Contents/MacOS/harness`。

```bash
harness auth channel desktop
```

之后 app 会显示**批准一次**和**拒绝**。每次答复都由 harness 核对：

- 发布、删除这类红线，要先输入目标名。
- 答复只对 app 当时显示的那条请求有效。请求已经不是那一条时，需要你重新看过再答。
- 批准只用一次，不会累计成长期授权。[凭据](authorization.zh-CN.md#按名字使用凭据)例外：批准在请求写明的范围内有效，按钮显示为**按上述范围批准**。
- 由 Agent 启动的 app 会被拒绝。

用 `harness auth channel desktop --remove` 取消。

**它依赖什么。** `desktop` 这个名字不是秘密。区分你和 Agent 靠的是读取进程信息，和保护你终端的办法一样，属于
[尽力而为](authorization.zh-CN.md#它拦不住什么)。能操控你鼠标和键盘的 Agent，可以在你的终端打字，也就可以点这个按钮。
如果你让 Agent 操控屏幕，就不要开启。

## 你的手机

点**手机**可以和 [Android app](android.zh-CN.md) 配对。配对之前，本 app 不监听任何端口。

## 验证过什么

| 平台 | 实际运行过的内容 |
|---|---|
| Linux（Ubuntu 24.04，虚拟显示） | 窗口对着真实 CLI 和临时主目录运行：总览、任务、证据、复制、批准红线、拒绝、拒收由 Agent 启动的 app、外部改动后的刷新、示例、被改动的证据记录，以及来源缺失、过旧和损坏。托盘数字和菜单通过 D-Bus 读取，没有在桌面环境里看过 |
| macOS | Apple 芯片和 Intel 原生构建，挂载 DMG、复制应用、校验签名并运行内置 CLI。 |
| Windows | 不支持 |
