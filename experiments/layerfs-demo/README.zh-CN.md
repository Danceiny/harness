# 在一台机器上对比 git worktree 和 LayerFS

[English](README.md)

Mac 和 Linux VPS 用同一个脚本。它拿本仓库当项目，在两组里各给三个写入者一个工作区，让他们的改动经过 harness 的发布检查进入 `main`，然后制造故障。**不运行 Agent，也不调用模型**：写入者由小脚本代替，钩子事件按 Claude Code 的格式手写。

## 运行

在每台机器上克隆本仓库，用普通用户运行（LayerFS 不允许 root 在本机挂载）：

```sh
experiments/layerfs-demo/demo.sh check    # 缺什么；不改动任何东西
experiments/layerfs-demo/demo.sh build    # 只需一次：从源码构建 harness 和 LayerFS
experiments/layerfs-demo/demo.sh run      # 约一分钟；写出 report.md
experiments/layerfs-demo/demo.sh clean    # 卸载并全部删除
```

| | macOS | Linux |
|---|---|---|
| 构建需要 | Xcode 命令行工具、rustup 和 Rust 1.85.1 | `build-essential pkg-config libssl-dev fuse3 git`、rustup 和 Rust 1.85.1、当前用户可用的 Docker Engine、Python 3.11 |
| `build` 会下载 | LayerFS 源码和依赖包 | 同左，外加镜像 `rust:1.85.1-bookworm` 和 `node:24-bookworm` |
| 挂载方式 | 本机回环 NFS | FUSE；没有 `/dev/fuse` 的容器型 VPS 不行 |

`check` 会说明每样缺的东西怎么装，但不替你装。脚本产生的内容都在 `~/hl-demo`（用 `DEMO_DIR` 换位置，路径要短），里面有它自己的 harness 主目录和 LayerFS 根目录：不碰 `~/.harness`、`~/.layerfs`、你的 git 设置和 Agent 工具。

- `run --full` 还会在两组里各运行一次 `make verify`，要很多分钟，并且需要带完整历史的克隆。
- `run --kill-daemon` 在 macOS 上也杀掉演示自己的 LayerFS 守护进程。Linux 上总会这样做；macOS 上失去服务的 NFS 挂载可能让访问它的程序卡一阵，所以要你主动开启。

## 检查什么

| 检查 | git worktree | LayerFS |
|---|---|---|
| 新工作区里有已安装的依赖（git 忽略它） | 没有 | 有 |
| 未经验证就发布 | 拒绝 | 拒绝 |
| 验证通过后运行给出的命令 | 放行：远端是本机目录。托管的远端会询问 | 询问 |
| `main` 前进之后发布 | 拒绝，harness 和 git 都拒绝 | 拒绝，harness 和 LayerFS 都拒绝 |
| 验证通过后，被忽略的依赖坏了 | 沿用旧的通过结果；git 不会把它带进 `main` | 重新运行门禁并失败；拒绝发布 |
| 门禁被放松成 `true` | 拒绝 | 拒绝 |
| 写入者被杀 | 文件还在 | 文件还在 |
| LayerFS 守护进程被杀 | 没有守护进程 | **未提交的内容丢失**；已提交的还在 |

结果与上表不同时，脚本以 1 退出。耗时和磁盘占用只测一次，如实打印，不是基准测试。第一部分的门禁是一个小替身，不是 harness 自己的门禁。

它没有展示：真实的 Agent 会话、Sandbox、PostgreSQL Store、多台机器共用一个 Store。
