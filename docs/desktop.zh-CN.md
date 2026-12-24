# 桌面 app

[English](desktop.md)

预览版，需从源码构建。目前没有下载包、签名和安装程序，名字也可能改。

这个 app 是验收台，跨你的所有项目回答三个问题：

- 什么在等你决定，影响什么，怎么撤销。
- Agent 说做完了，真的吗？每一项都有判定，每次运行都有命令、退出码、输出和提交。
- 下一个 Agent 从哪接着做？最近一次检查点，以及完整交接。

它不启动 Agent，不看 diff，不编辑任何东西，也没有账号。

## 构建与运行

需要当前稳定版 Rust，以及本仓库 `main` 的 harness CLI。Debian 或 Ubuntu 先安装 WebView：

```bash
sudo apt-get install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev
```

然后在仓库目录里运行：

```bash
cargo run --release --manifest-path apps/desktop/Cargo.toml
```

app 依次在 `$HARNESS_BIN`、安装脚本的位置、`PATH`、`~/.local/bin` 里找 CLI。没有 CLI 也能点**看一个示例**：
一个脚本编排的支付任务，先被拦下，修好，再验收通过。其中的判定和文档由 `apps/desktop/record-demo.py` 录自真实二进制。

## 显示什么

- **仍然有效的通过才算通过。** 检查之后代码改过，或 git 无法判断时，该项显示"改动前通过"，不算通过。豁免项从不显示为
  绿色。
- **决定。** app 不能批准。它只复制语句，例如 `approve R-… once`，由你作为单独一条消息发给 Agent，harness 照常
  核对（见[授权](authorization.zh-CN.md)）。
- **菜单栏。** 数字是等你处理的件数：请求和已停下的任务。没有就不显示数字。
- **出错时。** CLI 缺失、过旧，或记录无法读取，都会直接说明。最近一次读到的看板仍留在屏幕上，并注明是旧的。

它只通过 [JSON 命令](cli.zh-CN.md#供其他程序读取的-json)读取，不直接读文件，也不向 harness 写入任何内容。窗口获得焦点时
会重新读取，其余时间约每 15 秒一次；读取较慢时间隔更长。在 macOS 上关闭窗口后菜单栏图标仍在；在 Linux 上关闭窗口即退出。

## 验证过什么

| 平台 | 实际运行过的内容 |
|---|---|
| Linux（Ubuntu 24.04，虚拟显示） | 窗口对着真实 CLI 和临时主目录运行：总览、任务、证据、复制、外部改动后的刷新、示例、被改动的证据记录，以及来源缺失、过旧和损坏。托盘数字和菜单通过 D-Bus 读取，没有在桌面环境里看过 |
| macOS | 未运行 |
| Windows | 不支持 |
