# 参与 harness 开发

[English](AGENTS.md)

这个仓库本身就是 harness。如果你是正在修改它的 Agent：

- `make verify` 通过 `scripts/rust-test.sh` 运行全部 Rust 测试。默认每核并行一组，启用 Endpoint Security 扩展的 Mac 上最多并行 8 组。测试包括单元测试、通过真实二进制回放的黄金语料，以及对照二进制命令行校验的文档。每一部分都会运行，不受其他部分结果影响。只需要 Rust 工具链（1.85 或更高）、`git` 和 `ps`，不需要其他东西。`tests/installer.sh` 会在独立的主目录里真实运行安装脚本（`--fast` 跳过源码构建）。
- 纯文档变更（Markdown 和 `docs/`）用 `harness verify` 验证：在当前检出已有通过记录时只运行声明的 `docs` 部分（`make docs-check`），并说明跑了哪个部分及原因。新工作树里的第一次是整条门禁；混入 Rust、未知路径、待确认的契约变更或 `--whole` 时总是运行完整的 `make verify`。不要先预编译所有测试目标。`harness verify --part docs` 和 `make docs-check` 只是开发检查，永远不能抵扣 `harness done`。详见 [CONTRIBUTING.zh-CN.md](CONTRIBUTING.zh-CN.md#验证纯文档变更)。
- 产品只有一个 Rust 二进制（`rust/`），随附文本编译在内（`rust/data/`）。移植前的 Python 实现保留在 `legacy/` 下作为对照参考：不构建、不测试、不安装，也不是规范。
- 代码库规则见 [CONTRIBUTING.zh-CN.md](CONTRIBUTING.zh-CN.md)，设计缘由见 [docs/architecture.zh-CN.md](docs/architecture.zh-CN.md)。
- Rust 测试会自建临时主目录（`testutil::Home`）。不要在任何测试或实验中指向真实的 `~/.harness` 或真实 Agent 工具配置：始终使用 `HARNESS_HOME=<临时目录>`，没有设置它时绝不运行 `install.sh`——也不要只设它，因为它只搬工程师主目录。Agent 工具是挂在 `HOME` 下面的，所以只设 `HARNESS_HOME` 的安装照样会写真实的 `~/.claude`，而把 harness 撤下来是人的动作，不是 Agent 的。要跑安装器就通过 `tests/installer.sh`，它两个都搬。会话带着 `HARNESS_HOME=<临时目录>` 和 `HARNESS_SESSION` 运行 `harness` 命令时，会通过检出里的 `.harness/local/gate-home/<session>.json`（永不提交，`local/` 被忽略）和该主目录里的绑定，把 stop hook 指向这个主目录；没有 `HARNESS_HOME` 的 hook 在绑定一致、且所指主目录不是默认 `~/.harness`、检出目录或其 git 目录时就读它，阴性回答会点名读了哪个主目录（`docs/configuration.zh-CN.md#stop-闸门与会话自己的主目录`）。
- 测试失败是对产品的发现。修产品。
- 文档也受测试约束（`rust/tests/docs.rs`）：文档里写的每条 `harness …` 命令都必须存在于二进制命令行（`rust/command-line.txt`，由语法生成）且选项匹配，文档之间的链接必须能解析。
- 每个会话都会加载的文本（`rust/data/contract.md`、`rust/data/skill/SKILL.md`）有大小预算。方法论写进手册。
- 纠正若适用于后续贡献者，首次提出时就更新或引用 Git 中适用范围最小的规范或回归测试。不要把私人对话写进仓库。详见[记录共享规则](docs/concepts.zh-CN.md#记录共享规则)。
- 日常辅助能力默认接入既有流程。用全新主目录验证，用户无需配置、多跑命令或手动填报。提供本地结果统计，验证已有授权范围内的聚合上报路径。手动操作留给纠错和例外情况。
- 如实说明集成级别：跑了什么，针对什么版本跑的。
